//! `GET /api/stats/report`: the multi-dimension report.
//!
//! Up to four group-by dimensions, several metrics, conditions on the metric
//! values, any ordering, paging by offset, a totals row, the comparison
//! window and the audience toggle, answered by
//! [`micaforge_query::stats::report`]. The MCP `run_report` tool is the other
//! door onto the same function: both build their request with [`run`] from
//! one JSON shape, so a dashboard request and a tool call that ask the same
//! question get the same rows.
//!
//! The query string spells the JSON shape flat:
//!
//! - `dimensions=channel,country`, `metrics=visitors,bounce_rate`
//! - `order_by=-visitors,channel` (a leading `-` is descending)
//! - `having=[{"metric":"visitors","op":"gt","value":10}]` (JSON)
//! - `offset=`, `totals=true|false`, `goal=<id or name>`
//!
//! beside the ordinary envelope (`site`, a window, `filters`, `audience`,
//! `compare`, `limit`).

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use micaforge_core::{Audience, Dimension, Error, Metric, QueryEnvelope, Result};
use micaforge_query::stats::{
    self, GoalDef, MetricFilter, MetricOp, OrderKey, Report, ReportOrder, ReportSpec,
};
use micaforge_store::models::goals as goal_repo;
use micaforge_store::models::sites::Site;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::agents::{json_body, same_site};
use crate::error::ApiError;
use crate::extract::{Envelope, SiteAccess};
use crate::response::ok_meta;
use crate::state::AppState;

/// The report route.
pub fn router() -> Router<AppState> {
    Router::new().route("/api/stats/report", get(report))
}

/// The report's own query parameters, beside the envelope's.
#[derive(Debug, Default, Deserialize)]
struct ReportParams {
    dimensions: Option<String>,
    metrics: Option<String>,
    having: Option<String>,
    order_by: Option<String>,
    offset: Option<String>,
    totals: Option<String>,
    goal: Option<String>,
}

/// `GET /api/stats/report`.
async fn report(
    State(st): State<AppState>,
    access: SiteAccess,
    Envelope(env): Envelope,
    Query(params): Query<ReportParams>,
) -> std::result::Result<Json<Value>, ApiError> {
    same_site(&access, &env)?;
    let args = args_from_query(&params)?;
    let report = run(&st, &access.site, &env, &args).await?;
    let meta = json!({ "rows": report.rows.len(), "row_count": report.row_count });
    Ok(ok_meta(json_body(&report)?, meta))
}

/// The query string as the JSON shape [`run`] reads.
fn args_from_query(p: &ReportParams) -> Result<Value> {
    let list = |raw: &Option<String>| -> Vec<Value> {
        raw.as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_string()))
            .collect()
    };
    let order_by: Vec<Value> = list(&p.order_by)
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .map(|term| match term.strip_prefix('-') {
            Some(field) => json!({ "field": field, "desc": true }),
            None => json!({ "field": term, "desc": false }),
        })
        .collect();
    let having = match p.having.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => serde_json::from_str::<Value>(raw)
            .map_err(|_| Error::validation("having", "must be a JSON array of conditions"))?,
        None => Value::Null,
    };
    let offset = match p.offset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => json!(raw
            .parse::<u64>()
            .map_err(|_| Error::validation("offset", "must be a whole number"))?),
        None => Value::Null,
    };
    let totals = match p.totals.as_deref().map(str::trim) {
        Some("0" | "false" | "no") => json!(false),
        _ => json!(true),
    };
    Ok(json!({
        "dimensions": list(&p.dimensions),
        "metrics": list(&p.metrics),
        "having": having,
        "order_by": order_by,
        "offset": offset,
        "totals": totals,
        "goal": p.goal,
    }))
}

/// Run a report from its JSON arguments over an envelope already resolved
/// for `site`. The one function behind both doors.
pub(crate) async fn run(
    st: &AppState,
    site: &Site,
    env: &QueryEnvelope,
    args: &Value,
) -> Result<Report> {
    let spec = spec_from_args(args, env)?;
    let goal = match args.get("goal").and_then(Value::as_str).map(str::trim) {
        Some(reference) if !reference.is_empty() => Some(goal_of(st, site, reference).await?),
        _ => None,
    };
    stats::report(&st.ch, env, &spec, goal.as_ref()).await
}

/// The metrics a report shows when none are named.
fn default_metrics(audience: Audience) -> Vec<Metric> {
    match audience {
        Audience::Agent => vec![Metric::AgentFetches, Metric::UniqueAgents],
        Audience::Human | Audience::All => vec![Metric::Visitors, Metric::Pageviews],
    }
}

/// The report request from its JSON arguments.
pub(crate) fn spec_from_args(args: &Value, env: &QueryEnvelope) -> Result<ReportSpec> {
    let names = |key: &str| -> Result<Vec<String>> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str().map(|s| s.trim().to_string()).ok_or_else(|| {
                        Error::validation(key, "must be an array of names, such as [\"channel\"]")
                    })
                })
                .collect(),
            // One name where a list was meant is read as a list of one.
            Some(Value::String(one)) => Ok(vec![one.trim().to_string()]),
            Some(_) => Err(Error::validation(key, "must be an array of names")),
        }
    };

    let dimensions = names("dimensions")?
        .iter()
        .map(|d| Dimension::parse(d).map_err(|e| renamed(e, "dimensions")))
        .collect::<Result<Vec<_>>>()?;
    let mut metrics = names("metrics")?
        .iter()
        .map(|m| Metric::parse(m).map_err(|e| renamed(e, "metrics")))
        .collect::<Result<Vec<_>>>()?;
    if metrics.is_empty() {
        metrics = default_metrics(env.audience);
    }

    let having = match args.get("having") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.iter().map(having_of).collect::<Result<Vec<_>>>()?,
        Some(_) => {
            return Err(Error::validation(
                "having",
                "must be an array of {\"metric\", \"op\", \"value\"}",
            ))
        }
    };

    let order_by = match args.get("order_by") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| order_of(item, &dimensions))
            .collect::<Result<Vec<_>>>()?,
        Some(one) => vec![order_of(one, &dimensions)?],
    };

    let offset = match args.get("offset").and_then(Value::as_u64) {
        Some(offset) => offset,
        None => env.offset(),
    };

    Ok(ReportSpec {
        dimensions,
        metrics,
        having,
        order_by,
        limit: env.limit,
        offset: u32::try_from(offset).unwrap_or(u32::MAX),
        totals: args.get("totals").and_then(Value::as_bool).unwrap_or(true),
    })
}

/// One `having` condition.
fn having_of(item: &Value) -> Result<MetricFilter> {
    let metric = item
        .get("metric")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::validation("having", "each condition needs a `metric`"))?;
    let op = item
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::validation("having", "each condition needs an `op`"))?;
    let value = match item.get("value") {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|v| v.is_finite())
    .ok_or_else(|| Error::validation("having", "each condition needs a numeric `value`"))?;
    Ok(MetricFilter {
        metric: Metric::parse(metric).map_err(|e| renamed(e, "having"))?,
        op: MetricOp::parse(op)?,
        value,
    })
}

/// One ordering term: `{"field", "desc"}`, or a bare name with an optional
/// leading `-`. A requested dimension's name orders by that dimension;
/// anything else must be a metric.
fn order_of(item: &Value, dimensions: &[Dimension]) -> Result<ReportOrder> {
    let (field, desc) = match item {
        Value::String(term) => match term.trim().strip_prefix('-') {
            Some(field) => (field.to_string(), true),
            None => (term.trim().to_string(), false),
        },
        Value::Object(_) => {
            let field = item
                .get("field")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::validation("order_by", "each term needs a `field`"))?;
            let desc = match item.get("desc") {
                Some(Value::Bool(b)) => *b,
                _ => item.get("direction").and_then(Value::as_str) == Some("desc"),
            };
            (field.trim().to_string(), desc)
        }
        _ => {
            return Err(Error::validation(
                "order_by",
                "each term is {\"field\", \"desc\"} or a name",
            ))
        }
    };
    let key = match dimensions.iter().find(|d| d.as_str() == field) {
        Some(dimension) => OrderKey::Dimension(dimension.clone()),
        None => OrderKey::Metric(Metric::parse(&field).map_err(|_| {
            Error::validation(
                "order_by",
                format!("`{field}` is neither a requested dimension nor a metric"),
            )
        })?),
    };
    Ok(ReportOrder { key, desc })
}

/// A parse error re-filed under the report field that carried the name.
fn renamed(e: Error, field: &str) -> Error {
    match e {
        Error::Validation { message, .. } => Error::validation(field, message),
        other => other,
    }
}

/// A goal of `site`, by id or by name, for `conversions` and
/// `conversion_rate`.
async fn goal_of(st: &AppState, site: &Site, reference: &str) -> Result<GoalDef> {
    let row = match Uuid::parse_str(reference) {
        Ok(id) => {
            let row = goal_repo::get(&st.pg, id).await?;
            if row.site_id != site.id {
                return Err(Error::not_found("goal"));
            }
            row
        }
        Err(_) => goal_repo::list(&st.pg, site.id)
            .await?
            .into_iter()
            .find(|g| g.name.eq_ignore_ascii_case(reference))
            .ok_or_else(|| {
                Error::validation(
                    "goal",
                    format!("no goal `{reference}` on this site; call `list_goals`"),
                )
            })?,
    };
    GoalDef::parse(
        row.id.to_string(),
        row.name.clone(),
        &row.kind,
        &row.conditions.to_string(),
        row.value_cents,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use micaforge_core::TimeRange;

    fn env() -> QueryEnvelope {
        let range = TimeRange::new(
            Utc.with_ymd_and_hms(2026, 8, 1, 0, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 8, 8, 0, 0, 0).unwrap(),
            chrono_tz::UTC,
        );
        QueryEnvelope::new(1, range)
    }

    #[test]
    fn a_full_request_reads_into_a_spec() {
        let spec = spec_from_args(
            &json!({
                "dimensions": ["channel", "props.plan"],
                "metrics": ["visitors", "bounce_rate"],
                "having": [{ "metric": "visitors", "op": "gte", "value": 10 }],
                "order_by": [{ "field": "bounce_rate", "desc": true }, "channel"],
                "offset": 20,
                "totals": false
            }),
            &env(),
        )
        .unwrap();
        assert_eq!(spec.dimensions.len(), 2);
        assert_eq!(spec.metrics, vec![Metric::Visitors, Metric::BounceRate]);
        assert_eq!(spec.having[0].op, MetricOp::Gte);
        assert_eq!(spec.order_by[0].key, OrderKey::Metric(Metric::BounceRate));
        assert!(spec.order_by[0].desc);
        assert_eq!(
            spec.order_by[1].key,
            OrderKey::Dimension(Dimension::Channel)
        );
        assert_eq!(spec.offset, 20);
        assert!(!spec.totals);
    }

    #[test]
    fn defaults_follow_the_audience() {
        let mut agents = env();
        agents.audience = Audience::Agent;
        let spec = spec_from_args(&json!({}), &agents).unwrap();
        assert_eq!(
            spec.metrics,
            vec![Metric::AgentFetches, Metric::UniqueAgents]
        );
        assert!(spec.totals);
        assert_eq!(spec.offset, 0);
    }

    #[test]
    fn a_bad_name_is_refused_under_its_field() {
        let e = spec_from_args(&json!({ "dimensions": ["pagez"] }), &env()).unwrap_err();
        assert_eq!(e.field(), Some("dimensions"));
        let e = spec_from_args(&json!({ "metrics": ["hits"] }), &env()).unwrap_err();
        assert_eq!(e.field(), Some("metrics"));
        let e = spec_from_args(&json!({ "order_by": ["-nope"] }), &env()).unwrap_err();
        assert_eq!(e.field(), Some("order_by"));
        let e = spec_from_args(
            &json!({ "having": [{ "metric": "visitors", "op": "~", "value": 1 }] }),
            &env(),
        )
        .unwrap_err();
        assert_eq!(e.field(), Some("having"));
    }

    #[test]
    fn the_query_string_spells_the_same_request() {
        let args = args_from_query(&ReportParams {
            dimensions: Some("channel, country".into()),
            metrics: Some("visitors".into()),
            order_by: Some("-visitors,channel".into()),
            having: Some(r#"[{"metric":"visitors","op":"gt","value":5}]"#.into()),
            offset: Some("10".into()),
            totals: Some("false".into()),
            goal: None,
        })
        .unwrap();
        let spec = spec_from_args(&args, &env()).unwrap();
        assert_eq!(
            spec.dimensions,
            vec![Dimension::Channel, Dimension::Country]
        );
        assert!(spec.order_by[0].desc);
        assert_eq!(spec.having.len(), 1);
        assert_eq!(spec.offset, 10);
        assert!(!spec.totals);
    }
}
