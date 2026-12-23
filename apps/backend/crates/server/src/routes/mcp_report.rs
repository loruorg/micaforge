//! MCP `run_report`: the multi-dimension report.
//!
//! The second door onto `GET /api/stats/report`: the arguments go through
//! [`super::report::run`], the function that route calls, so a tool call and
//! a dashboard request asking the same question get the same rows. Site-scoped:
//! [`super::mcp`] authorises the site before [`call`] is asked.

use micaforge_core::Result;
use micaforge_query::stats::{MAX_REPORT_DIMENSIONS, MAX_REPORT_METRICS};
use micaforge_store::models::sites::Site;
use serde_json::{json, Value};

use super::mcp::{envelope_from_args, envelope_tool, DIMENSION_NAMES};
use crate::state::AppState;

/// This module's tool.
pub fn tools() -> Vec<Value> {
    let metric_names = json!([
        "visitors",
        "sessions",
        "pageviews",
        "events",
        "bounce_rate",
        "avg_duration",
        "median_duration",
        "views_per_session",
        "revenue",
        "answer_arrivals",
        "conversions",
        "conversion_rate",
        "agent_fetches",
        "agent_bytes",
        "unique_agents"
    ]);
    let mut tool = envelope_tool(
        "run_report",
        "The general report: up to four group-by dimensions at once, several metrics, \
filters on dimensions (`filters`) and on metric values (`having`), `order_by` on any requested \
metric or dimension, `limit` and `offset` paging, a totals row, the comparison window (each \
row's `previous` values) and the `audience` toggle. A session counts under every combination \
of values it touched. Rows come back as arrays in the order of `dimensions` and `metrics`. \
Metrics per audience: human: visitors, sessions, pageviews, events, bounce_rate, avg_duration, \
median_duration, views_per_session, revenue, answer_arrivals, conversions and conversion_rate (these two need \
`goal`); agent: agent_fetches, agent_bytes, unique_agents, visitors (agents), sessions \
(fetching hosts), pageviews (fetches); all: visitors, sessions, pageviews, agent_fetches, \
agent_bytes, unique_agents. Call `get_site_schema` for the event names, `props.<key>` keys \
and flag keys a site has.",
        &[
            (
                "dimensions",
                json!({
                    "type": "array",
                    "maxItems": MAX_REPORT_DIMENSIONS,
                    "items": { "type": "string" },
                    "description": format!("Group-by dimensions, in column order. Leave empty for one \
                row over everything. One of: {DIMENSION_NAMES}.")
                }),
            ),
            (
                "metrics",
                json!({
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_REPORT_METRICS,
                    "items": { "type": "string", "enum": metric_names },
                    "description": "Metrics, in column order. Default visitors and pageviews \
                (agent_fetches and unique_agents for the agent audience)."
                }),
            ),
            (
                "having",
                json!({
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "metric": { "type": "string", "description": "A requested metric." },
                            "op": { "type": "string", "enum": ["gt", "gte", "lt", "lte", "eq", "ne"] },
                            "value": { "type": "number", "description": "In the metric's unit; a rate is 0 to 100." }
                        },
                        "required": ["metric", "op", "value"],
                        "additionalProperties": false
                    },
                    "description": "Conditions on the metric values of each row, all of which must hold."
                }),
            ),
            (
                "order_by",
                json!({
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "field": { "type": "string", "description": "A requested metric or dimension." },
                            "desc": { "type": "boolean", "default": false }
                        },
                        "required": ["field"],
                        "additionalProperties": false
                    },
                    "description": "Ordering terms. Default: the first metric, descending."
                }),
            ),
            (
                "offset",
                json!({ "type": "integer", "minimum": 0, "description": "Rows to skip. Overrides `page`." }),
            ),
            (
                "totals",
                json!({ "type": "boolean", "default": true, "description": "Also return the metrics over the whole filtered population, before `having`. Distinct counts are not the sum of the rows." }),
            ),
            (
                "goal",
                json!({ "type": "string", "description": "A goal id or name from `list_goals`, for the conversions and conversion_rate metrics." }),
            ),
        ],
        &[],
    );
    let nullable_numbers = json!({ "type": "array", "items": { "type": ["number", "null"] } });
    tool["title"] = json!("Run a report");
    tool["outputSchema"] = json!({
        "type": "object",
        "properties": {
            "window": { "type": "object", "properties": {
                "start": { "type": "string" }, "end": { "type": "string" } } },
            "audience": { "type": "string" },
            "dimensions": { "type": "array", "items": { "type": "string" } },
            "metrics": { "type": "array", "items": { "type": "string" } },
            "rows": { "type": "array", "items": { "type": "object", "properties": {
                "dimensions": { "type": "array", "items": { "type": "string" } },
                "metrics": nullable_numbers,
                "previous": nullable_numbers
            }, "required": ["dimensions", "metrics"] } },
            "row_count": { "type": "integer" },
            "totals": { "type": ["array", "null"], "items": { "type": ["number", "null"] } },
            "previous_totals": { "type": ["array", "null"], "items": { "type": ["number", "null"] } }
        },
        "required": ["dimensions", "metrics", "rows", "row_count"]
    });
    vec![tool]
}

/// Run this module's tool on an authorised site, or `None` for a name it does
/// not own.
pub async fn call(st: &AppState, site: &Site, name: &str, args: &Value) -> Option<Result<Value>> {
    if name != "run_report" {
        return None;
    }
    Some(run_report(st, site, args).await)
}

async fn run_report(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let env = envelope_from_args(site, args)?;
    let report = super::report::run(st, site, &env, args).await?;
    let mut body = super::agents::json_body(&report)?;
    body["window"] = json!({ "start": env.range.start, "end": env.range.end });
    body["audience"] = json!(env.audience.as_str());
    Ok(body)
}
