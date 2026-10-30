//! `/api/ai/sessions*` — one question asked of many sessions.
//!
//! The reading lives in `micaforge_ai::sessions`; this module is its front
//! door. It keeps the analyst's rules (see the parent module): nothing leaves
//! the server without a configured model, the site is authorised before the
//! work starts, and a question takes one unit of the daily allowance.
//!
//! Reading a hundred sessions takes a minute or more, longer than a request
//! should stay open. So `POST` records the question, starts the work on a task
//! of its own and answers at once; the task writes its progress and then its
//! answer to the question's row, and the dashboard polls `GET` until the row
//! is done or failed. A reader who closes the tab finds the answer stored.

use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use micaforge_ai::{BaseQuery, Llm, SessionsProgress};
use micaforge_core::{Error, Result};
use micaforge_store::models::session_questions::{self, SessionQuestion};
use micaforge_store::models::sites::Site;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{
    base_of, failure_text, not_configured_response, site_reference, take_slot, tool_ctx, ApiResult,
    View,
};
use crate::extract::AuthUser;
use crate::response::ok;
use crate::routes::orgs::VIEWER;
use crate::routes::sites::{authorize_site, authorize_site_ref};
use crate::state::AppState;

/// The ceiling on one question, reads and model calls together.
///
/// Under `session_questions::STALE_AFTER_SECS`, so a question still working is
/// never closed as abandoned.
const DEADLINE: Duration = Duration::from_secs(240);

/// Time past [`DEADLINE`] the task is given to store what it has, after which
/// it is stopped whatever it is doing.
const GRACE: Duration = Duration::from_secs(30);

/// Longest question, in characters.
const MAX_QUESTION: usize = 500;

/// Questions listed at once.
const MAX_LISTED: i64 = 50;

/// Every route of a question about sessions.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/ai/sessions", get(list).post(start))
        .route("/api/ai/sessions/{id}", get(read).delete(remove))
}

/// A question about sessions, from the dashboard.
#[derive(Debug, Deserialize)]
struct StartBody {
    site: Value,
    question: String,
    /// Read only the sessions that have a recording.
    #[serde(default)]
    recorded: bool,
    #[serde(flatten)]
    view: View,
}

/// `POST /api/ai/sessions`.
async fn start(
    State(st): State<AppState>,
    auth: AuthUser,
    Json(body): Json<StartBody>,
) -> ApiResult<Response> {
    auth.require_session()?;
    let site = authorize_site_ref(&st, &site_reference(&body.site)?, auth.user.id, VIEWER).await?;
    let question = body
        .question
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let length = question.chars().count();
    if length == 0 || length > MAX_QUESTION {
        return Err(Error::validation(
            "question",
            format!("must be 1 to {MAX_QUESTION} characters"),
        )
        .into());
    }
    // Sessions are people's: whatever audience the screen showed, the
    // question is about them.
    let base = BaseQuery {
        audience: None,
        ..base_of(&body.view)?
    };
    let Some(llm) = Llm::from_config(&st.cfg) else {
        return Ok(not_configured_response());
    };
    // Before anything is stored, so a question over the limit leaves no trace.
    take_slot(&st, &site).await?;

    let scope = json!({
        "range": base.range,
        "start": base.start,
        "end": base.end,
        "tz": base.tz,
        "filters": body.view.filters.clone().filter(|f| !f.is_null()),
        "recorded": body.recorded,
    });
    let row = session_questions::create(
        &st.pg,
        micaforge_core::new_id(),
        site.id,
        auth.user.id,
        &question,
        &scope,
    )
    .await?;

    let id = row.id;
    let recorded = body.recorded;
    let task_st = st.clone();
    let task_site = site.clone();
    tokio::spawn(async move {
        let work = answer(&task_st, &task_site, &llm, base, &question, recorded, id);
        if tokio::time::timeout(DEADLINE + GRACE, work).await.is_err() {
            let message = format!(
                "reading the sessions took longer than {} seconds and was stopped",
                DEADLINE.as_secs()
            );
            if let Err(e) = session_questions::fail(&task_st.pg, id, &message).await {
                tracing::error!(error = %e, %id, "a stopped session question could not be closed");
            }
        }
    });

    Ok(ok(question_json(&row, &site)).into_response())
}

/// Read the sessions and store the answer, or the failure, on row `id`.
async fn answer(
    st: &AppState,
    site: &Site,
    llm: &Llm,
    base: BaseQuery,
    question: &str,
    recorded: bool,
    id: Uuid,
) {
    let (tx, mut rx) = mpsc::unbounded_channel::<SessionsProgress>();
    let pg = st.pg.clone();
    let relay = tokio::spawn(async move {
        let (mut matched, mut total, mut read) = (0i64, 0i32, 0i32);
        while let Some(event) = rx.recv().await {
            match event {
                SessionsProgress::Chosen {
                    matched: m,
                    total: t,
                } => {
                    matched = i64::try_from(m).unwrap_or(i64::MAX);
                    total = i32::try_from(t).unwrap_or(i32::MAX);
                }
                SessionsProgress::Read { read: r } => read = i32::try_from(r).unwrap_or(i32::MAX),
            }
            if let Err(e) = session_questions::progress(&pg, id, matched, total, read).await {
                tracing::warn!(error = %e, %id, "session question progress could not be stored");
            }
        }
    });

    let ctx = tool_ctx(st, site, base);
    let outcome =
        micaforge_ai::ask_sessions(llm, &ctx, question, recorded, Some(&tx), DEADLINE).await;
    drop(tx);
    let _ = relay.await;

    let stored = match outcome.and_then(|a| Ok((a.read, serde_json::to_value(&a)?))) {
        Ok((read, result)) => {
            let read = i32::try_from(read).unwrap_or(i32::MAX);
            session_questions::finish(&st.pg, id, read, &result).await
        }
        Err(e) => session_questions::fail(&st.pg, id, &failure_text(&e)).await,
    };
    if let Err(e) = stored {
        tracing::error!(error = %e, %id, "a session question's answer could not be stored");
    }
}

/// `?site=` for the list.
#[derive(Debug, Deserialize)]
struct SiteQuery {
    site: String,
}

/// `GET /api/ai/sessions?site=`.
async fn list(
    State(st): State<AppState>,
    auth: AuthUser,
    Query(q): Query<SiteQuery>,
) -> ApiResult<Json<Value>> {
    auth.require_session()?;
    let site = authorize_site_ref(&st, &q.site, auth.user.id, VIEWER).await?;
    let rows = session_questions::list(&st.pg, auth.user.id, site.id, MAX_LISTED).await?;
    Ok(ok(rows
        .iter()
        .map(|q| {
            json!({
                "id": q.id,
                "question": q.question,
                "status": q.status,
                "created_at": q.created_at,
                "matched": q.matched,
                "read": q.read,
                "recorded": q.recorded,
            })
        })
        .collect::<Vec<_>>()))
}

/// `GET /api/ai/sessions/{id}`.
///
/// The site is checked again, as a conversation's is: a person who lost
/// access to a site does not keep reading its sessions through an old answer.
async fn read(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require_session()?;
    let row = session_questions::get(&st.pg, id, auth.user.id).await?;
    let site = site_of(&st, &row, auth.user.id).await?;
    Ok(ok(question_json(&row, &site)))
}

/// `DELETE /api/ai/sessions/{id}`.
async fn remove(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require_session()?;
    if !session_questions::delete(&st.pg, id, auth.user.id).await? {
        return Err(Error::not_found("question").into());
    }
    Ok(ok(json!({ "deleted": id })))
}

/// The question's site, if the asker can still read it.
async fn site_of(st: &AppState, row: &SessionQuestion, user: Uuid) -> Result<Site> {
    match authorize_site(&st.pg, row.site_id, user, VIEWER).await {
        Err(Error::NotFound(_)) => Err(Error::not_found("question")),
        other => other,
    }
}

/// One question on the wire.
fn question_json(q: &SessionQuestion, site: &Site) -> Value {
    json!({
        "id": q.id,
        "site": site.site_id_u16(),
        "question": q.question,
        "status": q.status,
        "error": q.error,
        "scope": q.scope,
        "created_at": q.created_at,
        "updated_at": q.updated_at,
        "progress": { "read": q.read, "total": q.total },
        "matched": q.matched,
        "result": q.result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_reads_its_view_and_the_recorded_flag() {
        let body: StartBody = serde_json::from_value(json!({
            "site": 3,
            "question": "why did visitors leave /pricing?",
            "range": "7d",
            "filters": [{ "dimension": "pathname", "op": "is", "value": "/pricing" }],
            "recorded": true
        }))
        .unwrap();
        assert!(body.recorded);
        let base = base_of(&body.view).unwrap();
        assert_eq!(base.range.as_deref(), Some("7d"));
        assert!(base.filters.is_some());

        let plain: StartBody =
            serde_json::from_value(json!({ "site": "3", "question": "q" })).unwrap();
        assert!(!plain.recorded);
    }

    #[test]
    fn the_deadline_ends_before_a_running_question_counts_as_abandoned() {
        let stale = Duration::from_secs(session_questions::STALE_AFTER_SECS as u64);
        assert!(DEADLINE + GRACE < stale);
    }
}
