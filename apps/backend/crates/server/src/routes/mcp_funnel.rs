//! MCP `run_funnel_report`: an ordered funnel, ad hoc or saved.
//!
//! The same engine as `GET /api/stats/funnel/:id` ([`stats::funnel`], one
//! `windowFunnel` pass): steps must happen in order within the conversion
//! window. A call either names a saved funnel (`funnel`, loaded by the same
//! function that route uses) or gives its own `steps`, each a path pattern,
//! an event name, filters, or a mix. Site-scoped: [`super::mcp`] authorises
//! the site before [`call`] is asked.

use micaforge_core::{filters, Audience, Dimension, Error, FilterGroup, Result};
use micaforge_query::stats::{self, FunnelStepDef};
use micaforge_store::models::sites::Site;
use serde_json::{json, Value};

use super::behaviour::saved_funnel;
use super::mcp::{envelope_from_args, envelope_tool, string_argument, DIMENSION_NAMES};
use crate::state::AppState;

/// The conversion window when neither the call nor a saved funnel names one.
const DEFAULT_WINDOW_HOURS: u32 = 24;

/// Breakdown rows when the call does not say.
const DEFAULT_BREAKDOWN_ROWS: u32 = 10;

/// This module's tool.
pub fn tools() -> Vec<Value> {
    let mut tool = envelope_tool(
        "run_funnel_report",
        "An ordered funnel over people: how many visitors reached each step in order within \
`window_hours`, the drop-off between steps, the median seconds from the previous step, and the \
overall conversion. Give `steps` (2 to 12; each a `path` pattern where `*` matches any text, an \
`event` name, `filters`, or a mix) or a saved funnel's id in `funnel` (from `list_funnels`). \
`breakdown` splits the funnel by one dimension, read at each visitor's first step. The \
envelope's `filters` narrow which events count; `audience` must be human.",
        &[
            (
                "steps",
                json!({
                    "type": "array",
                    "minItems": 2,
                    "maxItems": 12,
                    "items": {
                        "type": "object",
                        "properties": {
                            "label": { "type": "string" },
                            "path": { "type": "string", "description": "A path, or a pattern with `*`: /pricing, /blog/*, *.pdf." },
                            "event": { "type": "string", "description": "A custom event name, from `get_site_schema`." },
                            "filters": { "description": "More conditions on the same event, in the `filters` shape." }
                        },
                        "additionalProperties": false
                    },
                    "description": "The ordered steps. Leave out when `funnel` is given."
                }),
            ),
            (
                "funnel",
                json!({ "type": "string", "description": "A saved funnel's id, from `list_funnels`, instead of `steps`." }),
            ),
            (
                "window_hours",
                json!({ "type": "integer", "minimum": 1, "maximum": 8760, "description": "How long a visitor has from the first step to the last. Default 24, or the saved funnel's." }),
            ),
            (
                "breakdown",
                json!({ "type": "string", "description": format!("Split by this dimension, read at the first step. One of: {DIMENSION_NAMES}.") }),
            ),
            (
                "breakdown_limit",
                json!({ "type": "integer", "minimum": 1, "maximum": 100, "default": DEFAULT_BREAKDOWN_ROWS, "description": "Most breakdown rows, by visitors who entered." }),
            ),
        ],
        &[],
    );
    tool["title"] = json!("Run a funnel report");
    tool["outputSchema"] = json!({
        "type": "object",
        "properties": {
            "window": { "type": "object" },
            "window_hours": { "type": "integer" },
            "entered": { "type": "integer" },
            "completed": { "type": "integer" },
            "conversion_rate": { "type": "number" },
            "steps": { "type": "array", "items": { "type": "object", "properties": {
                "index": { "type": "integer" },
                "label": { "type": "string" },
                "visitors": { "type": "integer" },
                "rate": { "type": "number" },
                "drop_off": { "type": "integer" },
                "drop_rate": { "type": "number" },
                "median_seconds_from_previous": { "type": ["number", "null"] }
            }, "required": ["index", "label", "visitors"] } },
            "breakdown": { "type": ["object", "null"] }
        },
        "required": ["entered", "completed", "conversion_rate", "steps"]
    });
    vec![tool]
}

/// Run this module's tool on an authorised site, or `None` for a name it does
/// not own.
pub async fn call(st: &AppState, site: &Site, name: &str, args: &Value) -> Option<Result<Value>> {
    if name != "run_funnel_report" {
        return None;
    }
    Some(run(st, site, args).await)
}

async fn run(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let env = envelope_from_args(site, args)?;
    if env.audience != Audience::Human {
        return Err(Error::validation(
            "audience",
            "a funnel follows people; leave `audience` out or set it to human",
        ));
    }

    let (name, steps, saved_window) = match string_argument(args, "funnel") {
        Some(id) => {
            let saved = saved_funnel(st, site.id, id).await?;
            let window = u32::try_from(saved.row.window_hours.max(1)).ok();
            (Some(saved.row.name.clone()), saved.defs, window)
        }
        None => (None, adhoc_steps(args)?, None),
    };
    let window_hours = args
        .get("window_hours")
        .and_then(Value::as_u64)
        .map(|h| h.clamp(1, 24 * 365) as u32)
        .or(saved_window)
        .unwrap_or(DEFAULT_WINDOW_HOURS);

    let report = stats::funnel(&st.ch, &env, &steps, window_hours).await?;

    let mut previous: Option<u64> = None;
    let shaped: Vec<Value> = report
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let drop_rate = match previous {
                Some(before) if before > 0 => round2(step.drop_off as f64 * 100.0 / before as f64),
                _ => 0.0,
            };
            previous = Some(step.visitors);
            json!({
                "index": index + 1,
                "label": step.label,
                "visitors": step.visitors,
                "rate": step.rate,
                "drop_off": step.drop_off,
                "drop_rate": drop_rate,
                "median_seconds_from_previous": step.median_s_from_previous,
            })
        })
        .collect();

    let breakdown = match string_argument(args, "breakdown") {
        Some(raw) => {
            let dimension = Dimension::parse(raw).map_err(|e| match e {
                Error::Validation { message, .. } => Error::validation("breakdown", message),
                other => other,
            })?;
            let limit = args
                .get("breakdown_limit")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(DEFAULT_BREAKDOWN_ROWS))
                .clamp(1, 100) as u32;
            let rows =
                stats::funnel_breakdown(&st.ch, &env, &steps, window_hours, &dimension, limit)
                    .await?;
            json!({ "dimension": dimension.as_str(), "rows": rows })
        }
        None => Value::Null,
    };

    let conversion_rate = if report.total_entered > 0 {
        round2(report.completed as f64 * 100.0 / report.total_entered as f64)
    } else {
        0.0
    };
    Ok(json!({
        "funnel": name,
        "window": { "start": env.range.start, "end": env.range.end },
        "window_hours": window_hours,
        "entered": report.total_entered,
        "completed": report.completed,
        "conversion_rate": conversion_rate,
        "steps": shaped,
        "breakdown": breakdown,
    }))
}

/// The call's own steps.
fn adhoc_steps(args: &Value) -> Result<Vec<FunnelStepDef>> {
    let items = args.get("steps").and_then(Value::as_array).ok_or_else(|| {
        Error::validation(
            "steps",
            "give 2 to 12 `steps`, or a saved funnel's id in `funnel`",
        )
    })?;
    items
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let text = |key: &str| step.get(key).and_then(Value::as_str);
            let filters = match step.get("filters").filter(|v| !v.is_null()) {
                Some(raw) => Some(parse_group(raw, index)?),
                None => None,
            };
            FunnelStepDef::adhoc(index, text("label"), text("path"), text("event"), filters)
        })
        .collect()
}

/// A step's `filters`, through the one filter parser.
fn parse_group(raw: &Value, index: usize) -> Result<FilterGroup> {
    filters::parse_filters(&raw.to_string()).map_err(|e| match e {
        Error::Validation { message, .. } => {
            Error::validation(format!("steps.{index}"), format!("filters: {message}"))
        }
        other => other,
    })
}

/// Two decimals.
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ad_hoc_steps_read_paths_events_and_filters() {
        let steps = adhoc_steps(&json!({ "steps": [
            { "path": "/pricing" },
            { "event": "signup", "label": "Signed up" },
            { "filters": [{ "dimension": "pathname", "op": "starts_with", "value": "/app" }] }
        ]}))
        .unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[1].label, "Signed up");
    }

    #[test]
    fn a_step_with_nothing_to_match_names_its_index() {
        let e = adhoc_steps(&json!({ "steps": [{ "path": "/a" }, { "label": "x" }] })).unwrap_err();
        assert_eq!(e.field(), Some("steps.1"));
        let e = adhoc_steps(&json!({})).unwrap_err();
        assert_eq!(e.field(), Some("steps"));
        let e = adhoc_steps(&json!({ "steps": [{ "path": "/a" },
            { "filters": [{ "dimension": "nope", "op": "is", "value": 1 }] }] }))
        .unwrap_err();
        assert_eq!(e.field(), Some("steps.1"));
    }
}
