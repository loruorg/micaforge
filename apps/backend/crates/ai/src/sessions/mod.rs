//! Questions asked of many sessions at once.
//!
//! "Why did visitors leave /pricing?" is not a question a report answers: the
//! numbers say how many left, not why. Each session's own timeline often
//! does say why, and a person could read a hundred of them. This module has
//! the model read them instead, and keeps the counting for itself:
//!
//! 1. **Choose.** The newest [`MAX_SESSIONS`] sessions in the caller's window
//!    and filters, or only the recorded ones. How many matched in all is kept,
//!    so the answer can say it read 100 of 2,310.
//! 2. **Write out.** Each session becomes a [`transcript`]: every hit in it,
//!    unfiltered, and, when it was recorded, the clicks, the fields typed
//!    into and what the page showed, from its [`replay`] frames.
//! 3. **Read.** The model is shown [`BATCH`] transcripts at a time and answers
//!    each one ([`reply::Verdict`]).
//! 4. **Group.** One more call makes themes of the relevant answers. If it
//!    fails, the sessions' own labels make them instead.
//! 5. **Count.** The server counts each theme's sessions. See [`reply`].
//!
//! With [`MAX_SESSIONS`] at 100 and [`BATCH`] at 10 a question is at most
//! eleven model calls of a few thousand tokens each: about as many tokens as
//! one long question to the analyst, which is why it takes one unit of the
//! daily allowance like any other question.
//!
//! The model reads only what the caller could open themselves: the site and
//! the filters are the [`ToolCtx`]'s, and what a transcript leaves out (who
//! the visitor was) is listed in [`transcript`].

pub mod replay;
pub mod reply;
pub mod transcript;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use chrono::{Duration as Span, Utc};
use futures::stream::{self, StreamExt};
use micaforge_core::{Audience, Error, Result};
use micaforge_query::stats::{self, Hit, SessionRow};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc::UnboundedSender;

use crate::llm::{ChatMessage, Llm};
use crate::tools::ToolCtx;
use reply::{Grouped, Verdict};

/// Most sessions one question reads.
pub const MAX_SESSIONS: u32 = 100;

/// Sessions shown to the model in one reading call.
///
/// Small enough that a reasoning model answers inside the default ceiling on
/// one call (`MICAFORGE_LLM_TIMEOUT_SECS`, 45 s).
pub const BATCH: usize = 10;

/// Reading calls in flight at once.
const READING_AT_ONCE: usize = 4;

/// Recordings digested at once. Each holds its frames in memory while it is.
const DIGESTS_AT_ONCE: usize = 4;

/// Most hits read per session. A transcript has room for fewer.
const MAX_HITS: u32 = 300;

/// Most replay frames read per recording.
const MAX_FRAMES: u32 = 5_000;

/// How far past the last selected session its later hits are looked for.
///
/// The sessions were chosen by their filtered hits, and a session goes on
/// after the window and after the hits that matched. A session ends after
/// thirty idle minutes, so a few hours finds the rest of nearly every one.
const AFTER_SLACK_HOURS: i64 = 6;

/// How far before the first selected session its hits are looked for, for the
/// hits before the first one the filters matched.
const BEFORE_SLACK_HOURS: i64 = 6;

/// The answer to a question about sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionsAnswer {
    /// Two or three sentences across the sessions.
    pub summary: String,
    /// Sessions the model read and answered.
    pub read: usize,
    /// Of those, the ones the question bore on.
    pub relevant: usize,
    /// Largest first; [`reply::OTHER`] last when present.
    pub themes: Vec<Theme>,
    /// Every session read, newest first.
    pub sessions: Vec<SessionAnswer>,
}

/// One theme of the answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    /// A short label.
    pub label: String,
    /// One sentence, or empty.
    pub description: String,
    /// How many sessions it holds: always `sessions.len()`.
    pub count: usize,
    /// The session ids in it.
    pub sessions: Vec<String>,
}

/// One session read, with its answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionAnswer {
    /// The session id.
    pub session_id: String,
    /// First hit, epoch milliseconds.
    pub started: i64,
    /// From the first hit to the last, in seconds.
    pub duration_s: f64,
    /// Pageviews.
    pub pages: u64,
    /// Device class.
    pub device_type: String,
    /// Browser.
    pub browser: String,
    /// Operating system.
    pub os: String,
    /// ISO-3166 alpha-2.
    pub country: String,
    /// First path.
    pub entry_path: String,
    /// Last path.
    pub exit_path: String,
    /// Whether it has a recording.
    pub recorded: bool,
    /// Whether the question bore on it.
    pub relevant: bool,
    /// The model's answer for it, empty when not relevant.
    pub answer: String,
    /// Indexes into [`SessionsAnswer::themes`].
    pub themes: Vec<usize>,
}

/// What the caller can show while the sessions are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionsProgress {
    /// The sessions are chosen.
    Chosen {
        /// Sessions in scope, before the cap.
        matched: u64,
        /// Sessions that will be read.
        total: usize,
    },
    /// More sessions are read.
    Read {
        /// Sessions read so far.
        read: usize,
    },
}

/// One chosen session, written out.
struct Chosen {
    reference: String,
    row: SessionRow,
    transcript: transcript::Transcript,
    recorded: bool,
}

/// Ask `question` of the sessions in `ctx`'s window and filters.
///
/// `recorded` reads only sessions with a recording. `deadline` bounds the
/// whole question; past it, what was read is grouped and answered, and a
/// question that read nothing fails.
pub async fn ask_sessions(
    llm: &Llm,
    ctx: &ToolCtx,
    question: &str,
    recorded: bool,
    progress: Option<&UnboundedSender<SessionsProgress>>,
    deadline: Duration,
) -> Result<SessionsAnswer> {
    let begun = Instant::now();
    let tell = |p: SessionsProgress| {
        if let Some(tx) = progress {
            // A reader who left is not a reason to stop.
            let _ = tx.send(p);
        }
    };

    let mut env = ctx.envelope(&json!({}))?;
    env.audience = Audience::Human;
    env.limit = MAX_SESSIONS;
    env.page = 1;
    let page = if recorded {
        stats::recorded_sessions(&ctx.ch, &env).await?
    } else {
        stats::sessions(&ctx.ch, &env).await?
    };
    let rows = page.rows;
    tell(SessionsProgress::Chosen {
        matched: page.total,
        total: rows.len(),
    });
    if rows.is_empty() {
        return Ok(SessionsAnswer {
            summary: "No sessions in this window match these filters, so there was nothing to \
                      read."
                .to_string(),
            read: 0,
            relevant: 0,
            themes: Vec::new(),
            sessions: Vec::new(),
        });
    }

    let chosen = write_out(ctx, rows).await?;

    // Read, a batch at a time.
    let reading = reply::reading_prompt(&ctx.site.domain);
    let mut verdicts: HashMap<String, Verdict> = HashMap::new();
    let mut failures: Vec<Error> = Vec::new();
    let calls: Vec<_> = chosen
        .chunks(BATCH)
        .map(|batch| read_batch(llm, &reading, question, batch, begun, deadline))
        .collect();
    let mut calls = stream::iter(calls).buffer_unordered(READING_AT_ONCE);
    while let Some(outcome) = calls.next().await {
        match outcome {
            Ok(read) => {
                for v in read {
                    verdicts.insert(v.reference.clone(), v);
                }
                tell(SessionsProgress::Read {
                    read: verdicts.len(),
                });
            }
            Err(e) => {
                tracing::warn!(error = %e, "a batch of sessions could not be read");
                failures.push(e);
            }
        }
    }
    drop(calls);
    if verdicts.is_empty() {
        return Err(failures
            .into_iter()
            .next()
            .unwrap_or_else(|| Error::Upstream("the model answered for no session".to_string())));
    }

    // Group.
    let relevant: Vec<&Verdict> = chosen
        .iter()
        .filter_map(|c| verdicts.get(&c.reference))
        .filter(|v| v.relevant)
        .collect();
    let (summary, grouped) = if relevant.is_empty() {
        (
            "None of the sessions read showed anything that bears on this question.".to_string(),
            Vec::new(),
        )
    } else {
        group(
            llm,
            ctx,
            question,
            &relevant,
            deadline.saturating_sub(begun.elapsed()),
        )
        .await
    };

    Ok(assemble(&chosen, &verdicts, summary, grouped))
}

/// Write out every chosen session: its hits, and its recording's moments.
async fn write_out(ctx: &ToolCtx, rows: Vec<SessionRow>) -> Result<Vec<Chosen>> {
    let site = ctx.site_id();
    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let first = rows
        .iter()
        .map(|r| r.started)
        .min()
        .unwrap_or_else(Utc::now);
    let last = rows.iter().map(|r| r.ended).max().unwrap_or_else(Utc::now);
    let from = first - Span::hours(BEFORE_SLACK_HOURS);
    let to = (last + Span::hours(AFTER_SLACK_HOURS)).min(Utc::now() + Span::hours(1));

    let mut hits: HashMap<String, Vec<Hit>> = HashMap::new();
    for (sid, hit) in stats::session_hits(&ctx.ch, site, from, to, &ids, MAX_HITS).await? {
        hits.entry(sid).or_default().push(hit);
    }
    let recorded: HashSet<String> =
        micaforge_query::replay::recorded_among(&ctx.ch, site, from, to, &ids)
            .await?
            .into_iter()
            .collect();

    // A recording that cannot be read still leaves the session's hits, so a
    // failed read costs that session its moments rather than the question.
    let reads: Vec<_> = ids
        .iter()
        .filter(|id| recorded.contains(*id))
        .map(|id| moments_of(ctx, id))
        .collect();
    let moments: HashMap<String, Vec<replay::Moment>> = stream::iter(reads)
        .buffer_unordered(DIGESTS_AT_ONCE)
        .collect()
        .await;

    let tz = ctx.tz();
    Ok(rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let reference = format!("S{}", i + 1);
            let is_recorded = recorded.contains(&row.id);
            let transcript = transcript::write(
                &reference,
                &row,
                hits.get(&row.id).map(Vec::as_slice).unwrap_or_default(),
                moments.get(&row.id).map(Vec::as_slice).unwrap_or_default(),
                is_recorded,
                tz,
            );
            Chosen {
                reference,
                row,
                transcript,
                recorded: is_recorded,
            }
        })
        .collect())
}

/// The moments of one session's recording, or none if it cannot be read.
async fn moments_of(ctx: &ToolCtx, id: &str) -> (String, Vec<replay::Moment>) {
    match micaforge_query::replay::reading_frames(&ctx.ch, ctx.site_id(), id, MAX_FRAMES).await {
        Ok(frames) => (id.to_string(), replay::digest(&frames)),
        Err(e) => {
            tracing::warn!(error = %e, session = %id, "a recording could not be read");
            (id.to_string(), Vec::new())
        }
    }
}

/// One reading call over `batch`.
async fn read_batch(
    llm: &Llm,
    reading: &str,
    question: &str,
    batch: &[Chosen],
    begun: Instant,
    deadline: Duration,
) -> Result<Vec<Verdict>> {
    let refs: Vec<String> = batch.iter().map(|c| c.reference.clone()).collect();
    let texts: Vec<&str> = batch.iter().map(|c| c.transcript.text.as_str()).collect();
    let messages = [
        ChatMessage::text("system", reading),
        ChatMessage::text("user", reply::reading_message(question, &texts)),
    ];
    let remaining = deadline.saturating_sub(begun.elapsed());
    match tokio::time::timeout(remaining, llm.chat(&messages, &[])).await {
        Ok(Ok(answer)) => reply::read_verdicts(&answer.message.content, &refs),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(timed_out(deadline)),
    }
}

/// Group the relevant answers into themes, by the model or by their labels.
async fn group(
    llm: &Llm,
    ctx: &ToolCtx,
    question: &str,
    relevant: &[&Verdict],
    remaining: Duration,
) -> (String, Vec<Grouped>) {
    let refs: Vec<String> = relevant.iter().map(|v| v.reference.clone()).collect();
    let messages = [
        ChatMessage::text("system", reply::grouping_prompt(&ctx.site.domain)),
        ChatMessage::text("user", reply::grouping_message(question, relevant)),
    ];
    let outcome = match tokio::time::timeout(remaining, llm.chat(&messages, &[])).await {
        Ok(Ok(reply)) => reply::read_grouping(&reply.message.content, &refs),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(Error::Upstream(
            "the grouping call ran out of time".to_string(),
        )),
    };
    match outcome {
        Ok((summary, themes)) if !themes.is_empty() => (summary, themes),
        Ok(_) | Err(_) => {
            if let Err(e) = &outcome {
                tracing::warn!(error = %e, "the answers could not be grouped by the model");
            }
            (
                "The answers below are grouped by the labels the model gave each session."
                    .to_string(),
                reply::group_by_labels(relevant),
            )
        }
    }
}

/// The answer, with every reference turned back into its session id.
fn assemble(
    chosen: &[Chosen],
    verdicts: &HashMap<String, Verdict>,
    summary: String,
    grouped: Vec<Grouped>,
) -> SessionsAnswer {
    let id_of: HashMap<&str, &str> = chosen
        .iter()
        .map(|c| (c.reference.as_str(), c.row.id.as_str()))
        .collect();
    let themes: Vec<Theme> = grouped
        .iter()
        .map(|g| {
            let sessions: Vec<String> = g
                .sessions
                .iter()
                .filter_map(|r| id_of.get(r.as_str()).map(|id| id.to_string()))
                .collect();
            Theme {
                label: g.label.clone(),
                description: g.description.clone(),
                count: sessions.len(),
                sessions,
            }
        })
        .collect();

    let sessions: Vec<SessionAnswer> = chosen
        .iter()
        .filter_map(|c| {
            let verdict = verdicts.get(&c.reference)?;
            let facts = &c.transcript.facts;
            Some(SessionAnswer {
                session_id: c.row.id.clone(),
                started: facts.started,
                duration_s: facts.duration_s,
                pages: facts.pages,
                device_type: c.row.device_type.clone(),
                browser: c.row.browser.clone(),
                os: c.row.os.clone(),
                country: c.row.country.trim().to_string(),
                entry_path: facts.entry_path.clone(),
                exit_path: facts.exit_path.clone(),
                recorded: c.recorded,
                relevant: verdict.relevant,
                answer: verdict.answer.clone(),
                themes: grouped
                    .iter()
                    .enumerate()
                    .filter(|(_, g)| g.sessions.contains(&c.reference))
                    .map(|(i, _)| i)
                    .collect(),
            })
        })
        .collect();

    SessionsAnswer {
        summary,
        read: sessions.len(),
        relevant: sessions.iter().filter(|s| s.relevant).count(),
        themes,
        sessions,
    }
}

/// The error for a question past its deadline.
fn timed_out(deadline: Duration) -> Error {
    Error::Upstream(format!(
        "reading the sessions took longer than {} seconds and was stopped",
        deadline.as_secs()
    ))
}
