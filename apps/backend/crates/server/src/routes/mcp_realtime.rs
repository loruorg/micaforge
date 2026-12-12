//! MCP `run_realtime_report`: the last half hour.
//!
//! The same reads as `GET /api/stats/realtime` ([`stats::realtime_over`]),
//! with the side lists over the last `minutes` instead of five. The feed of
//! single hits the dashboard shows is left out: a tool answers with
//! aggregates. Site-scoped: [`super::mcp`] authorises the site before
//! [`call`] is asked.

use chrono::{DateTime, Utc};
use micaforge_core::Result;
use micaforge_query::stats;
use micaforge_store::models::sites::Site;
use serde_json::{json, Value};

use super::mcp::envelope_from_args;
use crate::state::AppState;

/// The window when the call does not name one.
const DEFAULT_MINUTES: u64 = 30;

/// This module's tool.
pub fn tools() -> Vec<Value> {
    let rows = json!({ "type": "array", "items": { "type": "object", "properties": {
        "key": { "type": "string" }, "visitors": { "type": "integer" } } } });
    vec![json!({
        "name": "run_realtime_report",
        "title": "Realtime report",
        "description": "What is happening now: visitors in the last five minutes, AI agents in \
    the last five minutes, then over the last `minutes` (default 30): visitors, agent fetches, a \
    per-minute series of visitors and agent fetches, and the top pages, sources, countries and \
    the agents fetching right now with their busiest path.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "site": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "Numeric site id, from `list_sites`." },
                "minutes": { "type": "integer", "minimum": 1, "maximum": 60, "default": DEFAULT_MINUTES, "description": "The window of the lists and totals." }
            },
            "required": ["site"],
            "additionalProperties": false
        },
        "outputSchema": {
            "type": "object",
            "properties": {
                "minutes": { "type": "integer" },
                "visitors_now": { "type": "integer" },
                "agents_now": { "type": "integer" },
                "visitors": { "type": "integer" },
                "agent_fetches": { "type": "integer" },
                "per_minute": { "type": "array", "items": { "type": "object", "properties": {
                    "minute": { "type": "string" },
                    "visitors": { "type": "integer" },
                    "agent_fetches": { "type": "integer" } } } },
                "top_pages": rows,
                "top_sources": rows,
                "top_countries": rows,
                "agents": { "type": "array", "items": { "type": "object", "properties": {
                    "agent_id": { "type": "string" },
                    "operator": { "type": "string" },
                    "fetches": { "type": "integer" },
                    "last_seen": { "type": ["string", "null"] },
                    "top_path": { "type": "string" } } } }
            },
            "required": ["minutes", "visitors_now", "agents_now", "visitors", "agent_fetches",
                         "per_minute", "top_pages", "top_sources", "top_countries", "agents"]
        }
    })]
}

/// Run this module's tool on an authorised site, or `None` for a name it does
/// not own.
pub async fn call(st: &AppState, site: &Site, name: &str, args: &Value) -> Option<Result<Value>> {
    if name != "run_realtime_report" {
        return None;
    }
    Some(run(st, site, args).await)
}

async fn run(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let minutes = args
        .get("minutes")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_MINUTES)
        .clamp(1, 60) as u32;
    // The live window is the report's own; only the site is taken from here.
    let env = envelope_from_args(site, &json!({}))?;
    let live = stats::realtime_over(&st.ch, &env, minutes).await?;
    let per_minute: Vec<Value> = live
        .per_minute
        .iter()
        .map(|(t, visitors, fetches)| {
            json!({ "minute": instant(*t), "visitors": visitors, "agent_fetches": fetches })
        })
        .collect();
    let agents: Vec<Value> = live
        .top_agents
        .iter()
        .map(|a| {
            json!({
                "agent_id": a.agent_id,
                "operator": a.operator,
                "fetches": a.fetches,
                "last_seen": instant(a.last_seen),
                "top_path": a.top_path,
            })
        })
        .collect();
    Ok(json!({
        "minutes": live.window_minutes,
        "visitors_now": live.visitors_now,
        "agents_now": live.agents_now,
        "visitors": live.visitors_in_window,
        "agent_fetches": live.agent_fetches_in_window,
        "per_minute": per_minute,
        "top_pages": live.top_pages,
        "top_sources": live.top_sources,
        "top_countries": live.top_countries,
        "agents": agents,
    }))
}

/// Epoch milliseconds as RFC-3339, for a reader rather than a chart.
fn instant(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|t| t.to_rfc3339())
}
