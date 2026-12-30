//! The answers to a request that no route takes: an address that does not
//! exist (`404`) and a method that an address does not take (`405`).
//!
//! Programs and AI agents write addresses from memory, so each answer says
//! what to call instead. The body keeps the error envelope of
//! `docs/CONTRACT.md` §3.3.

use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// Where the endpoints are written down, as Markdown.
const REFERENCE: &str = "https://micaforge.com/docs/api/stats-api.md";

/// The reads and the lists a program looks for. Not every route: the ones the
/// documentation offers to a key.
const OFFERED: &[&str] = &[
    "/api/stats/overview",
    "/api/stats/timeseries",
    "/api/stats/breakdown",
    "/api/stats/report",
    "/api/stats/realtime",
    "/api/stats/pages",
    "/api/stats/sources",
    "/api/stats/locations",
    "/api/stats/devices",
    "/api/stats/performance",
    "/api/stats/goals",
    "/api/stats/journeys",
    "/api/stats/retention",
    "/api/stats/events",
    "/api/stats/errors",
    "/api/stats/sessions",
    "/api/stats/visitors",
    "/api/stats/export.csv",
    "/api/agents/overview",
    "/api/agents/breakdown",
    "/api/agents/timeseries",
    "/api/agents/coverage",
    "/api/agents/catalog",
    "/api/citation-gap",
    "/api/citation-gap/summary",
    "/api/policy",
    "/api/policy/violations",
    "/api/content/decay",
    "/api/revenue/overview",
    "/api/uptime/summary",
    "/api/export/raw",
    "/api/sites",
    "/api/goals",
    "/api/funnels",
    "/api/segments",
    "/api/flags",
    "/api/links",
    "/api/annotations",
    "/api/keys",
    "/api/orgs",
    "/api/track",
    "/api/log/edge",
    "/api/mcp",
    "/api/health",
];

/// Longest part of an unknown address that an answer repeats.
const MAX_ECHO: usize = 120;

/// The words of an address, in one form for a word and its plural.
fn words(path: &str) -> Vec<String> {
    path.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty() && !matches!(*w, "api" | "v1" | "v2"))
        .map(|w| {
            let w = w.to_ascii_lowercase();
            match w.strip_suffix('s') {
                Some(one) if w.len() > 3 => one.to_string(),
                _ => w,
            }
        })
        .collect()
}

/// True for the same word, or one with a letter changed, added or missing.
fn alike(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len().min(b.len()) < 4 || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let rest = |word: &[u8], skip: usize| word.get(same + skip..).unwrap_or_default().to_vec();
    rest(a, 1) == rest(b, 1) || rest(a, 0) == rest(b, 1) || rest(a, 1) == rest(b, 0)
}

/// At most three offered addresses that share a word with `path`, the closest
/// first. The last word names the subject, so it counts double.
fn closest(path: &str) -> Vec<&'static str> {
    let asked = words(path);
    let score = |offered: &str| -> usize {
        let has = words(offered);
        asked
            .iter()
            .enumerate()
            .filter(|(_, word)| has.iter().any(|known| alike(known, word)))
            .map(|(i, _)| if i + 1 == asked.len() { 2 } else { 1 })
            .sum()
    };
    let mut near: Vec<(usize, &str)> = OFFERED
        .iter()
        .map(|offered| (score(offered), *offered))
        .filter(|(score, _)| *score > 0)
        .collect();
    // Stable, so equal scores keep the order of the list.
    near.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let best = near.first().map_or(0, |(score, _)| *score);
    near.into_iter()
        .filter(|(score, _)| *score == best)
        .take(3)
        .map(|(_, offered)| offered)
        .collect()
}

fn echo(path: &str) -> String {
    path.chars().take(MAX_ECHO).collect()
}

fn refusal(status: StatusCode, code: &str, message: String) -> Response {
    let body = json!({ "error": { "code": code, "message": message } });
    (status, Json(body)).into_response()
}

/// `404` for an address that no route has.
pub fn no_route(method: &Method, path: &str) -> Response {
    let near = closest(path);
    let instead = if near.is_empty() {
        String::new()
    } else {
        format!(" The closest: {}.", near.join(", "))
    };
    refusal(
        StatusCode::NOT_FOUND,
        "not_found",
        format!(
            "There is no {method} {} on this Micaforge API.{instead} All endpoints: {REFERENCE}",
            echo(path)
        ),
    )
}

/// `405` for an address that takes other methods. The router adds `Allow`.
pub async fn no_method(method: Method, uri: Uri) -> Response {
    refusal(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        format!(
            "{} does not take {method}. The `Allow` header of this answer names the methods it takes.",
            echo(uri.path())
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn message(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        body["error"]["message"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_wrong_address_finds_the_one_it_means() {
        assert_eq!(closest("/api/stats/visitor"), ["/api/stats/visitors"]);
        assert_eq!(closest("/api/stats/pagess"), ["/api/stats/pages"]);
        assert_eq!(closest("/api/stats/overveiw").len(), 3, "two letters off");
        assert_eq!(closest("/api/v1/sites"), ["/api/sites"]);
        assert_eq!(closest("/stats/overview")[0], "/api/stats/overview");
        assert_eq!(
            closest("/api/citation_gap/summary"),
            ["/api/citation-gap/summary"]
        );
        assert!(closest("/wp-login.php").is_empty());
        assert!(closest("/api").is_empty());
        assert!(closest("/api/stats/nonsense").len() <= 3);
    }

    #[tokio::test]
    async fn the_answer_says_what_to_call_and_repeats_little() {
        let response = no_route(&Method::GET, "/api/stats/visitor");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let text = message(response).await;
        assert!(
            text.contains("There is no GET /api/stats/visitor"),
            "{text}"
        );
        assert!(text.contains("The closest: /api/stats/visitors."), "{text}");
        assert!(text.contains(REFERENCE), "{text}");

        let long = format!("/{}", "x".repeat(5_000));
        assert!(message(no_route(&Method::GET, &long)).await.len() < 400);
    }

    /// An address that is offered and does not exist would send the caller
    /// from one `404` to the next.
    #[test]
    fn every_offered_address_is_a_route() {
        let mut source = String::new();
        let mut folders = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/routes"
        ))];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    source.push_str(&std::fs::read_to_string(path).unwrap());
                }
            }
        }
        for offered in OFFERED {
            assert!(
                source.contains(&format!("\"{offered}\"")),
                "{offered} is not a route"
            );
        }
    }
}
