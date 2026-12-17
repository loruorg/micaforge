//! MCP reads of what people did and how the site held up: retention cohorts,
//! journeys, goal conversions, Core Web Vitals and the error register.
//!
//! Each tool is the second door onto one function its HTTP route calls too
//! ([`super::behaviour`] and [`super::stats`]), so a tool and the dashboard
//! screen read the same numbers. Site-scoped: [`super::mcp`] authorises the
//! site before [`call`] is asked.

use micaforge_core::{Dimension, Error, Result};
use micaforge_store::models::sites::Site;
use serde_json::{json, Value};

use super::behaviour::{errors_report, goals_report, journeys_report, retention_report};
use super::mcp::{envelope_from_args, envelope_tool, string_argument, DIMENSION_NAMES};
use super::stats::performance_report;
use crate::state::AppState;

/// Cohorts in a retention grid when the call does not say.
const DEFAULT_COHORTS: u64 = 12;

/// Hops of a journey graph when the call does not say.
const DEFAULT_DEPTH: u64 = 4;

/// This module's tools.
pub fn tools() -> Vec<Value> {
    vec![
        envelope_tool(
            "get_retention",
            "Retention cohorts: visitors grouped by the period of their first visit (the \
`granularity`, week by default), and for each later period the share who came back. Each cohort \
has its label, size and the percentage per period.",
            &[(
                "cohorts",
                json!({ "type": "integer", "minimum": 1, "maximum": 52, "default": DEFAULT_COHORTS, "description": "How many cohorts, newest last." }),
            )],
            &[],
        ),
        envelope_tool(
            "get_journeys",
            "The paths people take through the site, as a graph: nodes are pages at each step of \
a session, links are moves from one page to the next, each with the sessions that made it. \
`start` anchors the graph to sessions that began on that path.",
            &[
                (
                    "depth",
                    json!({ "type": "integer", "minimum": 2, "maximum": 8, "default": DEFAULT_DEPTH, "description": "Steps to follow." }),
                ),
                (
                    "start",
                    json!({ "type": "string", "description": "Only sessions whose first page is this path." }),
                ),
            ],
            &[],
        ),
        envelope_tool(
            "get_goal_conversions",
            "Conversions per configured goal over the window: conversions, converting visitors, \
the conversion rate (converting visitors over visitors, a percentage), revenue and a \
per-bucket trend, plus the site's sessions, visitors and its rate for any goal. \
Use `run_report` with `goal` to split one goal's conversions by dimensions.",
            &[],
            &[],
        ),
        envelope_tool(
            "get_web_vitals",
            "Core Web Vitals (LCP, CLS, INP, FCP, TTFB) as real visitors measured them: the \
p50, p75 and p95 for the whole site with the comparison window, or the p75 per value of \
`dimension` (such as pathname or device_type) with a good, needs-improvement or poor rating.",
            &[(
                "dimension",
                json!({ "type": "string", "description": format!("Split by this dimension. One of: {DIMENSION_NAMES}.") }),
            )],
            &[],
        ),
        envelope_tool(
            "list_errors",
            "Client-side exceptions grouped by fingerprint: name, message, occurrences, affected \
visitors and sessions, first and last seen, release, top page, browsers, status (open, \
resolved, ignored) and a trend, with totals and facets. With `fingerprint`, one group in full: \
its stack, where and when it fired, by page, browser and OS.",
            &[
                (
                    "release",
                    json!({ "type": "string", "description": "Only this release." }),
                ),
                (
                    "fingerprint",
                    json!({ "type": "string", "description": "One group, from a row's `fingerprint`." }),
                ),
            ],
            &[],
        ),
    ]
}

/// Run one of this module's tools on an authorised site, or `None` for a name
/// it does not own.
pub async fn call(st: &AppState, site: &Site, name: &str, args: &Value) -> Option<Result<Value>> {
    let done = match name {
        "get_retention" => retention(st, site, args).await,
        "get_journeys" => journeys(st, site, args).await,
        "get_goal_conversions" => match envelope_from_args(site, args) {
            Ok(env) => goals_report(st, site.id, &env).await,
            Err(e) => Err(e),
        },
        "get_web_vitals" => vitals(st, site, args).await,
        "list_errors" => errors(st, site, args).await,
        _ => return None,
    };
    Some(done)
}

async fn retention(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let mut args = args.clone();
    if let Some(map) = args.as_object_mut() {
        // A cohort per week over a quarter is the grid a person reads first.
        if !map.contains_key("range") && !map.contains_key("start") {
            map.insert("range".into(), json!("90d"));
        }
        if !map.contains_key("granularity") {
            map.insert("granularity".into(), json!("week"));
        }
    }
    let env = envelope_from_args(site, &args)?;
    let cohorts = args
        .get("cohorts")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_COHORTS)
        .clamp(1, 52) as u32;
    retention_report(st, &env, cohorts).await
}

async fn journeys(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let env = envelope_from_args(site, args)?;
    let depth = args
        .get("depth")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_DEPTH)
        .clamp(2, 8) as u32;
    journeys_report(st, &env, depth, string_argument(args, "start")).await
}

async fn vitals(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let env = envelope_from_args(site, args)?;
    let dimension = string_argument(args, "dimension")
        .map(Dimension::parse)
        .transpose()?;
    performance_report(st, &env, dimension.as_ref()).await
}

async fn errors(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let env = envelope_from_args(site, args)?;
    let fingerprint = string_argument(args, "fingerprint");
    let mut body = errors_report(
        st,
        site.id,
        &env,
        string_argument(args, "release"),
        fingerprint,
    )
    .await?;
    match (&mut body, fingerprint) {
        // The sessions one error fired in are single visits; a tool answers
        // with aggregates.
        (Value::Object(map), Some(_)) => {
            map.remove("sessions");
            Ok(body)
        }
        (Value::Null, Some(fp)) => Err(Error::not_found(format!(
            "error group {fp} in this window; widen `range` or call `list_errors` without a fingerprint"
        ))),
        _ => Ok(body),
    }
}
