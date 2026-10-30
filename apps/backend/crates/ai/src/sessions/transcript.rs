//! One session, written out as the timeline the model reads.
//!
//! A transcript is a header (when, how long, on what, from where) and one
//! line per thing that happened, each with its time from the session's start:
//!
//! ```text
//! <session S3>
//! Tuesday 14:02, 6 min 12 s, 3 pages, desktop, Chrome on macOS, PT, arrived by search (google.com). Recorded.
//! 0:00 viewed /pricing "Pricing"
//! 0:41 clicked button "Yearly"
//! 1:10 rage click on button.cta
//! 1:30 error TypeError: x is undefined (checkout.js)
//! 6:12 the session ended on /docs
//! </session>
//! ```
//!
//! What a transcript never carries: the visitor's hash or `identify()` id,
//! `identify` hits and their traits, a query string, a city, or a property
//! value that is an email address. The model needs what a person did, not who
//! they were.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use micaforge_query::stats::{Hit, SessionRow};
use serde_json::Value as Json;

use super::replay::Moment;

/// Longest transcript, in characters.
///
/// Twenty of these and the instructions fit in a 32k-token context with room
/// for the answer, which is the smallest window the models an operator is
/// likely to point at have.
pub const MAX_CHARS: usize = 2_400;

/// Longest property summary on one line, in characters.
const MAX_PROPS: usize = 140;

/// Longest property value, in characters.
const MAX_VALUE: usize = 48;

/// Property keys whose values are never sent.
const PERSONAL_KEYS: &[&str] = &[
    "email",
    "e-mail",
    "phone",
    "password",
    "token",
    "address",
    "first_name",
    "last_name",
    "full_name",
    "ip",
];

/// What the result shows beside a session's answer, measured over all of its
/// hits rather than the filtered ones that chose it.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    /// First hit, epoch milliseconds.
    pub started: i64,
    /// From the first hit to the last, in seconds.
    pub duration_s: f64,
    /// Pageviews.
    pub pages: u64,
    /// First path.
    pub entry_path: String,
    /// Last path.
    pub exit_path: String,
}

/// One session, written out.
#[derive(Debug, Clone)]
pub struct Transcript {
    /// The text the model reads.
    pub text: String,
    /// The numbers beside the answer.
    pub facts: Facts,
}

/// Write session `reference` (`S1`, `S2`, …) from its row, its hits and the
/// moments of its recording, if it has one.
pub fn write(
    reference: &str,
    row: &SessionRow,
    hits: &[Hit],
    moments: &[Moment],
    recorded: bool,
    tz: Tz,
) -> Transcript {
    let hits: Vec<&Hit> = hits.iter().filter(|h| h.kind != "identify").collect();
    let started = hits
        .first()
        .map(|h| h.t)
        .unwrap_or_else(|| row.started.timestamp_millis())
        .min(moments.first().map(|m| m.t).unwrap_or(i64::MAX));
    let ended = hits
        .last()
        .map(|h| h.t)
        .unwrap_or_else(|| row.ended.timestamp_millis())
        .max(moments.last().map(|m| m.t).unwrap_or(i64::MIN));
    let pageviews: Vec<&&Hit> = hits.iter().filter(|h| h.kind == "pageview").collect();
    let facts = Facts {
        started,
        duration_s: ((ended - started).max(0) as f64) / 1000.0,
        pages: pageviews.len() as u64,
        entry_path: pageviews
            .first()
            .map(|h| h.pathname.clone())
            .unwrap_or_else(|| row.entry_path.clone()),
        exit_path: pageviews
            .last()
            .map(|h| h.pathname.clone())
            .unwrap_or_else(|| row.exit_path.clone()),
    };

    let mut lines: Vec<(i64, String)> = hits
        .iter()
        .filter_map(|h| hit_line(h).map(|text| (h.t, text)))
        .chain(moments.iter().map(|m| (m.t, m.text.clone())))
        .collect();
    // Stable, so a hit and a moment at the same instant keep their order.
    lines.sort_by_key(|(t, _)| *t);
    if !facts.exit_path.is_empty() {
        lines.push((ended, format!("the session ended on {}", facts.exit_path)));
    }

    let header = header(row, &facts, recorded, tz);
    let body: Vec<String> = lines
        .into_iter()
        .map(|(t, text)| format!("{} {text}", clock(t - started)))
        .collect();
    let open = format!("<session {reference}>");
    let close = "</session>";
    let room = MAX_CHARS.saturating_sub(open.len() + header.len() + close.len() + 3);
    let text = format!("{open}\n{header}\n{}\n{close}", fit(&body, room));
    Transcript { text, facts }
}

/// The session's first line.
fn header(row: &SessionRow, facts: &Facts, recorded: bool, tz: Tz) -> String {
    let when = DateTime::<Utc>::from_timestamp_millis(facts.started)
        .unwrap_or(row.started)
        .with_timezone(&tz)
        .format("%A %H:%M");
    let mut parts = vec![
        when.to_string(),
        span(facts.duration_s),
        format!(
            "{} {}",
            facts.pages,
            if facts.pages == 1 { "page" } else { "pages" }
        ),
    ];
    if !row.device_type.is_empty() {
        parts.push(row.device_type.clone());
    }
    match (row.browser.is_empty(), row.os.is_empty()) {
        (false, false) => parts.push(format!("{} on {}", row.browser, row.os)),
        (false, true) => parts.push(row.browser.clone()),
        (true, false) => parts.push(row.os.clone()),
        (true, true) => {}
    }
    if !row.country.trim().is_empty() {
        parts.push(row.country.trim().to_string());
    }
    let from = match (row.channel.as_str(), row.referrer_host.as_str()) {
        ("" | "direct", _) => "arrived directly".to_string(),
        (channel, "") => format!("arrived by {}", channel.replace('_', " ")),
        (channel, host) => format!("arrived by {} ({host})", channel.replace('_', " ")),
    };
    parts.push(from);
    if row.revenue > 0.0 {
        parts.push("paid".to_string());
    }
    let mut out = parts.join(", ");
    out.push('.');
    if recorded {
        out.push_str(" Recorded.");
    }
    out
}

/// One hit as a line, or nothing for a hit that says nothing alone.
fn hit_line(h: &Hit) -> Option<String> {
    let props = props_of(&h.props);
    let with = |head: String| {
        if props.is_empty() {
            head
        } else {
            format!("{head} {{{props}}}")
        }
    };
    let line = match h.kind.as_str() {
        "pageview" => {
            let title = h.page_title.trim();
            if title.is_empty() {
                format!("viewed {}", h.pathname)
            } else {
                format!("viewed {} \"{}\"", h.pathname, short(title, MAX_VALUE))
            }
        }
        "engagement" => {
            if h.duration_ms == 0 && h.scroll_pct == 0 {
                return None;
            }
            format!(
                "on {} for {} in all, scrolled {}%",
                h.pathname,
                span(f64::from(h.duration_ms) / 1000.0),
                h.scroll_pct
            )
        }
        "custom" => with(format!("event {}", h.event_name)),
        "outbound" => with(format!("left the site by a link on {}", h.pathname)),
        "file_download" => with(format!("downloaded a file from {}", h.pathname)),
        "form" => with(format!("submitted a form on {}", h.pathname)),
        "frustration" => with(format!(
            "{} on {}",
            h.event_name.replace('_', " "),
            h.pathname
        )),
        "web_vitals" => with(format!("page speed on {}", h.pathname)),
        "error" => error_line(h),
        other => with(format!("{other} {}", h.event_name)),
    };
    Some(line)
}

/// An error, as its name, message and file.
fn error_line(h: &Hit) -> String {
    let props: Json = serde_json::from_str(&h.props).unwrap_or(Json::Null);
    let get = |k: &str| {
        props
            .get(k)
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let name = get("name").unwrap_or("Error");
    let message = get("message").map(|m| short(m, 100)).unwrap_or_default();
    let file = get("filename")
        .map(|f| {
            f.rsplit('/')
                .next()
                .unwrap_or(f)
                .split('?')
                .next()
                .unwrap_or(f)
        })
        .map(|f| format!(" ({})", short(f, MAX_VALUE)))
        .unwrap_or_default();
    format!("error on {}: {name}: {message}{file}", h.pathname)
}

/// A hit's properties as `key: value, …`, short, with personal values left out.
fn props_of(raw: &str) -> String {
    let Ok(Json::Object(map)) = serde_json::from_str::<Json>(raw) else {
        return String::new();
    };
    let mut out = String::new();
    for (key, value) in &map {
        if PERSONAL_KEYS.contains(&key.to_ascii_lowercase().as_str()) {
            continue;
        }
        let value = match value {
            Json::String(s) if looks_like_email(s) => continue,
            Json::String(s) => short(s, MAX_VALUE),
            Json::Number(n) => n.to_string(),
            Json::Bool(b) => b.to_string(),
            _ => continue,
        };
        let part = format!("{}: {value}", short(key, 32));
        if out.chars().count() + part.chars().count() + 2 > MAX_PROPS {
            break;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&part);
    }
    out
}

fn looks_like_email(s: &str) -> bool {
    let s = s.trim();
    match s.split_once('@') {
        Some((user, host)) => !user.is_empty() && host.contains('.') && !s.contains(' '),
        None => false,
    }
}

/// The lines that fit in `room` characters: the start and the end of the
/// session, with what was left out between them counted.
///
/// A session is most often asked about for how it began and how it ended, so
/// a long one keeps both and loses its middle.
fn fit(lines: &[String], room: usize) -> String {
    let total: usize = lines.iter().map(|l| l.len() + 1).sum();
    if total <= room {
        return lines.join("\n");
    }
    let budget = room.saturating_sub(40);
    let head_room = budget * 3 / 5;
    let mut head = Vec::new();
    let mut used = 0;
    for line in lines {
        if used + line.len() + 1 > head_room {
            break;
        }
        used += line.len() + 1;
        head.push(line.as_str());
    }
    let mut tail = Vec::new();
    for line in lines[head.len()..].iter().rev() {
        if used + line.len() + 1 > budget {
            break;
        }
        used += line.len() + 1;
        tail.push(line.as_str());
    }
    tail.reverse();
    let left_out = lines.len() - head.len() - tail.len();
    let mut out = head.join("\n");
    out.push_str(&format!("\n… {left_out} lines left out …"));
    if !tail.is_empty() {
        out.push('\n');
        out.push_str(&tail.join("\n"));
    }
    out
}

/// `m:ss` from the session's start.
fn clock(offset_ms: i64) -> String {
    let s = offset_ms.max(0) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// "45 s", "6 min 12 s", "1 h 3 min".
fn span(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// `text` on one line, at most `max` characters.
fn short(text: &str, max: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= max {
        return one_line;
    }
    let mut out: String = one_line.chars().take(max - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn row() -> SessionRow {
        SessionRow {
            id: "s1".into(),
            visitor_id: "v-secret".into(),
            identified_id: "user-42@acme.test".into(),
            started: Utc.timestamp_millis_opt(1_000_000).unwrap(),
            ended: Utc.timestamp_millis_opt(1_060_000).unwrap(),
            duration_s: 60.0,
            pageviews: 1,
            events: 2,
            entry_path: "/pricing".into(),
            exit_path: "/pricing".into(),
            channel: "search".into(),
            source: "google".into(),
            referrer_host: "google.com".into(),
            country: "PT".into(),
            region: "Lisbon".into(),
            city: "Lisbon".into(),
            device_type: "desktop".into(),
            browser: "Safari".into(),
            os: "macOS".into(),
            is_bounce: false,
            revenue: 0.0,
        }
    }

    fn hit(t: i64, kind: &str, name: &str, path: &str, props: &str) -> Hit {
        Hit {
            t,
            kind: kind.into(),
            event_name: name.into(),
            pathname: path.into(),
            page_title: if kind == "pageview" {
                "Pricing".into()
            } else {
                String::new()
            },
            referrer: String::new(),
            duration_ms: 0,
            scroll_pct: 0,
            props: props.into(),
        }
    }

    #[test]
    fn a_session_reads_as_a_timeline_without_who_it_was() {
        let hits = vec![
            hit(1_000_000, "pageview", "", "/pricing", "{}"),
            hit(
                1_001_000,
                "identify",
                "",
                "/pricing",
                r#"{"email":"a@b.test"}"#,
            ),
            hit(
                1_030_000,
                "custom",
                "plan_toggle",
                "/pricing",
                r#"{"period":"yearly","email":"a@b.test","contact":"c@d.test"}"#,
            ),
            hit(
                1_060_000,
                "error",
                "",
                "/pricing",
                r#"{"name":"TypeError","message":"x is undefined","filename":"https://acme.test/js/checkout.js?v=3"}"#,
            ),
        ];
        let moments = vec![Moment {
            t: 1_020_000,
            text: "clicked button \"Yearly\"".into(),
        }];
        let t = write("S3", &row(), &hits, &moments, true, chrono_tz::UTC);
        assert!(t.text.starts_with("<session S3>\n"));
        assert!(t
            .text
            .contains("Safari on macOS, PT, arrived by search (google.com). Recorded."));
        assert!(t.text.contains("0:00 viewed /pricing \"Pricing\""));
        assert!(t.text.contains("0:20 clicked button \"Yearly\""));
        assert!(t.text.contains("0:30 event plan_toggle {period: yearly}"));
        assert!(t
            .text
            .contains("1:00 error on /pricing: TypeError: x is undefined (checkout.js)"));
        assert!(t
            .text
            .ends_with("the session ended on /pricing\n</session>"));
        for leak in [
            "v-secret", "user-42", "a@b.test", "c@d.test", "Lisbon", "v=3",
        ] {
            assert!(!t.text.contains(leak), "{leak} leaked");
        }
        assert_eq!(t.facts.pages, 1);
        assert_eq!(t.facts.duration_s, 60.0);
    }

    #[test]
    fn a_long_session_keeps_its_start_and_its_end() {
        let hits: Vec<Hit> = (0..400)
            .map(|i| {
                hit(
                    1_000_000 + i * 1000,
                    "pageview",
                    "",
                    &format!("/p/{i}"),
                    "{}",
                )
            })
            .collect();
        let t = write("S1", &row(), &hits, &[], false, chrono_tz::UTC);
        assert!(t.text.len() <= MAX_CHARS, "{} chars", t.text.len());
        assert!(t.text.contains("viewed /p/0 "));
        assert!(t.text.contains("lines left out"));
        assert!(t.text.contains("the session ended on /p/399"));
        assert_eq!(t.facts.exit_path, "/p/399");
    }

    #[test]
    fn spans_and_clocks_read_plainly() {
        assert_eq!(span(45.2), "45 s");
        assert_eq!(span(372.0), "6 min 12 s");
        assert_eq!(span(3780.0), "1 h 3 min");
        assert_eq!(clock(372_000), "6:12");
    }
}
