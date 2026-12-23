//! The multi-dimension report: several group-by dimensions, several metrics,
//! conditions on the metrics, any ordering, paging, totals and a comparison.
//!
//! [`super::breakdown`] answers "which X drove the most Y" for one X. This
//! answers the same question for up to [`MAX_REPORT_DIMENSIONS`] at once
//! ("visitors by channel and country, where visitors > 10, ordered by bounce
//! rate"), over the same sources and with the same attribution: a session is
//! counted under every combination of values it touched.
//!
//! ## One statement shape per audience
//!
//! - `human` rebuilds the session rollup from the filtered event stream, one
//!   row per session and key combination ([`sessions_subquery_keys`]), and
//!   reads core's metric expressions off it, as the breakdown does.
//! - `agent` groups `agent_events` directly: `visitors` is distinct agents,
//!   `sessions` distinct fetching hosts, `pageviews` fetches.
//! - `all` groups the normalised union of both traces.
//!
//! Every key is projected as `toString(...) AS k<i>` and every metric as
//! `... AS m<j>`, so no alias can shadow a column a metric reads. The page
//! comes back as two arrays per row, which keeps one Rust row type for any
//! number of keys and metrics.
//!
//! ## What is never interpolated
//!
//! A property or flag key, a metric threshold, and the key tuples of a
//! comparison are bind parameters. The only text formatted into a statement is
//! this crate's own: column expressions from [`Dimension::column_expr`],
//! aggregates from [`metric_sql`], aliases, and the clamped `LIMIT`/`OFFSET`.

use std::collections::HashMap;

use clickhouse::Row;
use micaforge_core::{
    time::previous_period, Audience, Dimension, Error, Metric, MetricUnit, QueryEnvelope, Result,
    Table,
};
use micaforge_store::Ch;
use serde::{Deserialize, Serialize};

use crate::exec::{fetch_all, fetch_optional, round2};
use crate::sql::{
    audience_records, compile_union_filters, envelope_over, scope_predicate,
    sessions_subquery_keys, union_projection, Param,
};
use crate::stats::GoalDef;

/// Most group-by dimensions one report takes.
pub const MAX_REPORT_DIMENSIONS: usize = 4;

/// Most metrics one report takes.
pub const MAX_REPORT_METRICS: usize = 10;

/// Largest page.
const MAX_REPORT_LIMIT: u32 = 10_000;

/// Deepest offset. Past this, a caller wants an export, not a page.
const MAX_REPORT_OFFSET: u32 = 1_000_000;

/// Every fixed dimension, by wire name, for the "use one of" sentence of a
/// validation error. `props.<key>` and `flag.<key>` are added where they apply.
const FIXED_DIMENSIONS: &[&str] = &[
    "pathname",
    "entry_path",
    "exit_path",
    "hostname",
    "page_title",
    "querystring",
    "hash",
    "referrer",
    "referrer_host",
    "channel",
    "source",
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "browser",
    "browser_version",
    "os",
    "os_version",
    "device_type",
    "screen_class",
    "language",
    "timezone",
    "country",
    "region",
    "city",
    "asn_org",
    "is_datacenter",
    "event_name",
    "visitor_id",
    "identified_id",
    "experiment",
    "variant",
    "revenue",
    "agent_id",
    "operator",
    "purpose",
    "verified",
    "robots_allowed",
    "status",
    "content_type",
    "format",
];

/// The metrics the human trace answers.
const HUMAN_METRICS: &[Metric] = &[
    Metric::Visitors,
    Metric::Sessions,
    Metric::Pageviews,
    Metric::Events,
    Metric::BounceRate,
    Metric::AvgDuration,
    Metric::MedianDuration,
    Metric::ViewsPerSession,
    Metric::Revenue,
    Metric::AnswerArrivals,
    Metric::Conversions,
    Metric::ConversionRate,
];

/// The metrics the agent trace answers.
const AGENT_METRICS: &[Metric] = &[
    Metric::AgentFetches,
    Metric::AgentBytes,
    Metric::UniqueAgents,
    Metric::Visitors,
    Metric::Sessions,
    Metric::Pageviews,
];

/// The metrics the union answers. The session-quality metrics are absent for
/// the reason the overview gives: a bounce rate beside a visitor count that
/// includes crawlers would be two populations in one row.
const ALL_METRICS: &[Metric] = &[
    Metric::Visitors,
    Metric::Sessions,
    Metric::Pageviews,
    Metric::AgentFetches,
    Metric::AgentBytes,
    Metric::UniqueAgents,
];

/// The metrics a report can compute for an audience.
pub fn report_metrics(audience: Audience) -> &'static [Metric] {
    match audience {
        Audience::Human => HUMAN_METRICS,
        Audience::Agent => AGENT_METRICS,
        Audience::All => ALL_METRICS,
    }
}

/// The aggregate behind a metric for an audience, or `None` when that trace
/// does not measure it.
///
/// The human expressions read the rebuilt rollup: `pageviews` and `events` are
/// per-session counts there, so they are summed; `revenue_sum` is every
/// purchase in the session rather than the largest; `answer_arrival` marks a
/// session with any answer-engine page. The rate metrics are core's own.
pub(crate) fn metric_sql(audience: Audience, metric: Metric) -> Option<&'static str> {
    match audience {
        Audience::Human => match metric {
            Metric::Visitors => Some("uniq(visitor_id)"),
            Metric::Sessions => Some("uniq(session_id)"),
            Metric::Pageviews => Some("sum(pageviews)"),
            Metric::Events => Some("sum(events)"),
            Metric::Revenue => Some("sum(revenue_sum)"),
            Metric::AnswerArrivals => Some("uniqIf(session_id, answer_arrival = 1)"),
            Metric::BounceRate
            | Metric::AvgDuration
            | Metric::MedianDuration
            | Metric::ViewsPerSession
            | Metric::Conversions
            | Metric::ConversionRate => Some(metric.select_expr()),
            _ => None,
        },
        Audience::Agent => match metric {
            Metric::Visitors | Metric::UniqueAgents => Some("uniq(agent_id)"),
            Metric::Sessions => Some("uniq(ip_hash)"),
            Metric::Pageviews | Metric::AgentFetches => Some("count()"),
            Metric::AgentBytes => Some("sum(bytes)"),
            _ => None,
        },
        Audience::All => match metric {
            Metric::Visitors | Metric::Sessions => Some(metric.select_expr()),
            Metric::Pageviews => Some("countIf(kind = 'pageview') + countIf(is_agent = 1)"),
            Metric::AgentFetches => Some("countIf(is_agent = 1)"),
            Metric::AgentBytes => Some("sumIf(bytes, is_agent = 1)"),
            Metric::UniqueAgents => Some("uniqIf(agent_id, is_agent = 1)"),
            _ => None,
        },
    }
}

// ---------------------------------------------------------------------------
// The request
// ---------------------------------------------------------------------------

/// How a `having` condition compares a metric to its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricOp {
    /// Greater than.
    Gt,
    /// Greater than or equal.
    Gte,
    /// Less than.
    Lt,
    /// Less than or equal.
    Lte,
    /// Equal.
    Eq,
    /// Not equal.
    Ne,
}

impl MetricOp {
    /// Parse `gt`, `gte`, `lt`, `lte`, `eq`, `ne`, or the symbol for each.
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim() {
            "gt" | ">" => Ok(MetricOp::Gt),
            "gte" | ">=" => Ok(MetricOp::Gte),
            "lt" | "<" => Ok(MetricOp::Lt),
            "lte" | "<=" => Ok(MetricOp::Lte),
            "eq" | "=" | "==" => Ok(MetricOp::Eq),
            "ne" | "!=" | "<>" => Ok(MetricOp::Ne),
            other => Err(Error::validation(
                "having",
                format!("`{other}` is not a comparison; use gt, gte, lt, lte, eq or ne"),
            )),
        }
    }

    /// The wire spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            MetricOp::Gt => "gt",
            MetricOp::Gte => "gte",
            MetricOp::Lt => "lt",
            MetricOp::Lte => "lte",
            MetricOp::Eq => "eq",
            MetricOp::Ne => "ne",
        }
    }

    /// The SQL operator, ours.
    fn sql(&self) -> &'static str {
        match self {
            MetricOp::Gt => ">",
            MetricOp::Gte => ">=",
            MetricOp::Lt => "<",
            MetricOp::Lte => "<=",
            MetricOp::Eq => "=",
            MetricOp::Ne => "!=",
        }
    }
}

/// A condition on an aggregated metric: SQL's `HAVING`.
#[derive(Debug, Clone)]
pub struct MetricFilter {
    /// The metric tested. Must be one of the report's metrics.
    pub metric: Metric,
    /// The comparison.
    pub op: MetricOp,
    /// The threshold, in the metric's own unit (a percentage is 0 to 100).
    pub value: f64,
}

/// What a report is ordered by.
#[derive(Debug, Clone, PartialEq)]
pub enum OrderKey {
    /// One of the report's dimensions, by its value.
    Dimension(Dimension),
    /// One of the report's metrics.
    Metric(Metric),
}

/// One ordering term.
#[derive(Debug, Clone)]
pub struct ReportOrder {
    /// The dimension or metric.
    pub key: OrderKey,
    /// Descending when true.
    pub desc: bool,
}

/// Everything a report is asked for beyond the envelope.
///
/// The envelope still decides the site, the window, the filters, the
/// audience and the comparison. `limit` and `offset` here replace the
/// envelope's page, because a report is paged by row offset.
#[derive(Debug, Clone)]
pub struct ReportSpec {
    /// Group-by dimensions, zero to [`MAX_REPORT_DIMENSIONS`]. Zero gives one
    /// row over the whole population.
    pub dimensions: Vec<Dimension>,
    /// Metrics, one to [`MAX_REPORT_METRICS`], in column order.
    pub metrics: Vec<Metric>,
    /// Conditions on the metrics, all of which must hold.
    pub having: Vec<MetricFilter>,
    /// Ordering. Empty means the first metric, descending.
    pub order_by: Vec<ReportOrder>,
    /// Rows per page, clamped to 1..=10,000.
    pub limit: u32,
    /// Rows to skip.
    pub offset: u32,
    /// Also compute the metrics over the whole filtered population.
    pub totals: bool,
}

impl ReportSpec {
    /// Check the request against what the audience's trace records.
    ///
    /// Every refusal names its field (`dimensions`, `metrics`, `having`,
    /// `order_by`) and says what would be accepted instead, because the caller
    /// is often a model that will try again with exactly what the sentence
    /// tells it.
    pub fn validate(&self, audience: Audience, has_goal: bool) -> Result<()> {
        let aud = audience.as_str();

        if self.dimensions.len() > MAX_REPORT_DIMENSIONS {
            return Err(Error::validation(
                "dimensions",
                format!(
                    "takes at most {MAX_REPORT_DIMENSIONS} dimensions and {} were given; \
                     drop some or run a second report",
                    self.dimensions.len()
                ),
            ));
        }
        for (i, d) in self.dimensions.iter().enumerate() {
            if self.dimensions[..i].contains(d) {
                return Err(Error::validation(
                    "dimensions",
                    format!("`{d}` is listed twice; list each dimension once"),
                ));
            }
            if *d == Dimension::Goal {
                return Err(Error::validation(
                    "dimensions",
                    "`goal` cannot be grouped by; ask for the `conversions` metric with a goal \
                     instead",
                ));
            }
            if !audience_records(d, audience) {
                return Err(Error::validation(
                    "dimensions",
                    format!(
                        "`{d}` is not recorded for audience `{aud}`; use one of: {}",
                        dimensions_for(audience)
                    ),
                ));
            }
        }

        if self.metrics.is_empty() {
            return Err(Error::validation(
                "metrics",
                format!(
                    "name at least one metric; for audience `{aud}` use any of: {}",
                    metric_names(audience)
                ),
            ));
        }
        if self.metrics.len() > MAX_REPORT_METRICS {
            return Err(Error::validation(
                "metrics",
                format!(
                    "takes at most {MAX_REPORT_METRICS} metrics and {} were given",
                    self.metrics.len()
                ),
            ));
        }
        for (i, m) in self.metrics.iter().enumerate() {
            if self.metrics[..i].contains(m) {
                return Err(Error::validation(
                    "metrics",
                    format!("`{m}` is listed twice; list each metric once"),
                ));
            }
            if *m == Metric::GapRatio {
                return Err(Error::validation(
                    "metrics",
                    "`gap_ratio` compares two traces per page and has no meaning per group; \
                     read the Citation Gap report instead",
                ));
            }
            if metric_sql(audience, *m).is_none() {
                return Err(Error::validation(
                    "metrics",
                    format!(
                        "`{m}` is not measured for audience `{aud}`; use any of: {}",
                        metric_names(audience)
                    ),
                ));
            }
            if matches!(m, Metric::Conversions | Metric::ConversionRate) && !has_goal {
                return Err(Error::validation(
                    "metrics",
                    format!("`{m}` needs a goal to count against; name the goal"),
                ));
            }
        }

        for h in &self.having {
            if !self.metrics.contains(&h.metric) {
                return Err(Error::validation(
                    "having",
                    format!(
                        "a condition can test only a requested metric; add `{}` to metrics",
                        h.metric
                    ),
                ));
            }
            if !h.value.is_finite() {
                return Err(Error::validation(
                    "having",
                    format!("the threshold for `{}` must be a finite number", h.metric),
                ));
            }
        }

        for o in &self.order_by {
            let present = match &o.key {
                OrderKey::Dimension(d) => self.dimensions.contains(d),
                OrderKey::Metric(m) => self.metrics.contains(m),
            };
            if !present {
                let name = match &o.key {
                    OrderKey::Dimension(d) => d.as_str(),
                    OrderKey::Metric(m) => m.as_str().to_string(),
                };
                let mut known: Vec<String> = self.dimensions.iter().map(|d| d.as_str()).collect();
                known.extend(self.metrics.iter().map(|m| m.as_str().to_string()));
                return Err(Error::validation(
                    "order_by",
                    format!(
                        "`{name}` is not in this report; order by one of: {}",
                        known.join(", ")
                    ),
                ));
            }
        }

        Ok(())
    }
}

/// The dimensions an audience records, for a validation sentence.
fn dimensions_for(audience: Audience) -> String {
    let mut names: Vec<String> = FIXED_DIMENSIONS
        .iter()
        .filter_map(|name| Dimension::parse(name).ok())
        .filter(|d| *d != Dimension::Goal && audience_records(d, audience))
        .map(|d| d.as_str())
        .collect();
    if audience_records(&Dimension::Prop("k".into()), audience) {
        names.push("props.<key>".into());
    }
    if audience_records(&Dimension::Flag("k".into()), audience) {
        names.push("flag.<key>".into());
    }
    names.join(", ")
}

/// The metric names an audience answers, for a validation sentence.
fn metric_names(audience: Audience) -> String {
    report_metrics(audience)
        .iter()
        .map(Metric::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------
// The answer
// ---------------------------------------------------------------------------

/// One row of a report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportRow {
    /// The value of each dimension, in the report's dimension order, exactly as
    /// stored (an empty string is "not set").
    pub dimensions: Vec<String>,
    /// The value of each metric, in the report's metric order. `null` where no
    /// row contributed to a rate.
    pub metrics: Vec<Option<f64>>,
    /// The same metrics over the comparison window, when one was asked for. A
    /// combination absent from that window reads zero for a count and `null`
    /// for a rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Vec<Option<f64>>>,
}

/// A report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    /// Dimension wire names, the column order of [`ReportRow::dimensions`].
    pub dimensions: Vec<String>,
    /// Metric wire names, the column order of [`ReportRow::metrics`].
    pub metrics: Vec<String>,
    /// This page.
    pub rows: Vec<ReportRow>,
    /// How many rows pass the `having` conditions, across every page.
    pub row_count: u64,
    /// The metrics over the whole filtered population, ungrouped and before
    /// `having`, when asked for. Distinct counts are not the sum of the rows.
    pub totals: Option<Vec<Option<f64>>>,
    /// [`Report::totals`] over the comparison window.
    pub previous_totals: Option<Vec<Option<f64>>>,
}

#[derive(Debug, Row, Deserialize)]
struct RawRow {
    dims: Vec<String>,
    vals: Vec<Option<f64>>,
    row_count: u64,
}

#[derive(Debug, Row, Deserialize)]
struct CountRow {
    v: u64,
}

/// Run a report.
///
/// `goal` is needed only for `conversions` and `conversion_rate`. The
/// comparison window, when the envelope asks for one, is computed for the
/// rows on this page only: their key tuples are bound into the second
/// statement, so a deep table does not cost a second full table.
pub async fn report(
    ch: &Ch,
    env: &QueryEnvelope,
    spec: &ReportSpec,
    goal: Option<&GoalDef>,
) -> Result<Report> {
    spec.validate(env.audience, goal.is_some())?;

    let (sql, params) = page_statement(env, spec, goal)?;
    let raw = fetch_all::<RawRow>(ch, "report", &sql, &params).await?;

    let row_count = match raw.first() {
        Some(r) => r.row_count,
        // An empty page past the end still owes the caller the count.
        None if spec.offset > 0 => {
            let (sql, params) = count_statement(env, spec, goal)?;
            fetch_optional::<CountRow>(ch, "report_count", &sql, &params)
                .await?
                .map(|r| r.v)
                .unwrap_or(0)
        }
        None => 0,
    };

    let mut rows: Vec<ReportRow> = raw
        .into_iter()
        .map(|r| ReportRow {
            dimensions: r.dims,
            metrics: clean(r.vals),
            previous: None,
        })
        .collect();

    let totals = if spec.totals {
        Some(totals_for(ch, env, &spec.metrics, goal).await?)
    } else {
        None
    };

    let mut previous_totals = None;
    if let Some(prev) = previous_period(&env.range, env.compare) {
        let earlier = envelope_over(env, &prev);
        if !rows.is_empty() {
            let keys: Vec<Vec<String>> = rows.iter().map(|r| r.dimensions.clone()).collect();
            let (sql, params) =
                keys_statement(&earlier, &spec.dimensions, &spec.metrics, goal, &keys)?;
            let found: HashMap<Vec<String>, Vec<Option<f64>>> =
                fetch_all::<RawRow>(ch, "report_compare", &sql, &params)
                    .await?
                    .into_iter()
                    .map(|r| (r.dims, clean(r.vals)))
                    .collect();
            for row in &mut rows {
                row.previous = Some(
                    found
                        .get(&row.dimensions)
                        .cloned()
                        .unwrap_or_else(|| absent(&spec.metrics)),
                );
            }
        }
        if spec.totals {
            previous_totals = Some(totals_for(ch, &earlier, &spec.metrics, goal).await?);
        }
    }

    Ok(Report {
        dimensions: spec.dimensions.iter().map(Dimension::as_str).collect(),
        metrics: spec
            .metrics
            .iter()
            .map(|m| m.as_str().to_string())
            .collect(),
        rows,
        row_count,
        totals,
        previous_totals,
    })
}

/// The metrics over a whole window, ungrouped.
async fn totals_for(
    ch: &Ch,
    env: &QueryEnvelope,
    metrics: &[Metric],
    goal: Option<&GoalDef>,
) -> Result<Vec<Option<f64>>> {
    let (sql, params) = totals_statement(env, metrics, goal)?;
    Ok(fetch_optional::<RawRow>(ch, "report_totals", &sql, &params)
        .await?
        .map(|r| clean(r.vals))
        .unwrap_or_else(|| absent(metrics)))
}

/// Round every finite value to two decimals; a non-finite one (an average
/// over nothing) is an absence.
fn clean(values: Vec<Option<f64>>) -> Vec<Option<f64>> {
    values
        .into_iter()
        .map(|v| v.filter(|x| x.is_finite()).map(round2))
        .collect()
}

/// What a combination that did not occur measures: zero of every count, and
/// no rate at all.
fn absent(metrics: &[Metric]) -> Vec<Option<f64>> {
    metrics
        .iter()
        .map(|m| match m.unit() {
            MetricUnit::Count | MetricUnit::Bytes | MetricUnit::Currency => Some(0.0),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Statements
// ---------------------------------------------------------------------------

/// The grouped statement: `k0..` and `m0..` per group, nothing else.
fn grouped(
    env: &QueryEnvelope,
    dims: &[Dimension],
    metrics: &[Metric],
    goal: Option<&GoalDef>,
) -> Result<(String, Vec<Param>)> {
    let audience = env.audience;
    let metric_selects = metrics
        .iter()
        .enumerate()
        .map(|(j, m)| {
            metric_sql(audience, *m)
                .map(|expr| format!("{expr} AS m{j}"))
                .ok_or_else(|| {
                    Error::validation(
                        "metrics",
                        format!("`{m}` is not measured for audience `{}`", audience.as_str()),
                    )
                })
        })
        .collect::<Result<Vec<_>>>()?;
    let group_clause = if dims.is_empty() {
        String::new()
    } else {
        let keys: Vec<String> = (0..dims.len()).map(|i| format!("k{i}")).collect();
        format!("\nGROUP BY {}", keys.join(", "))
    };

    match audience {
        Audience::Human => {
            let conversion = if metrics
                .iter()
                .any(|m| matches!(m, Metric::Conversions | Metric::ConversionRate))
            {
                let goal = goal.ok_or_else(|| {
                    Error::validation("metrics", "conversions need a goal to count against")
                })?;
                Some(goal.predicate()?)
            } else {
                None
            };
            let (sub, params) = sessions_subquery_keys(
                env,
                dims,
                conversion
                    .as_ref()
                    .map(|(sql, p)| (sql.as_str(), p.clone())),
            )?;
            let mut selects: Vec<String> = (0..dims.len())
                .map(|i| format!("toString(bkey{i}) AS k{i}"))
                .collect();
            selects.extend(metric_selects);
            Ok((
                format!("SELECT {}\nFROM ({sub}){group_clause}", selects.join(", ")),
                params,
            ))
        }

        Audience::Agent => {
            let mut params = Vec::new();
            let mut selects = Vec::new();
            for (i, d) in dims.iter().enumerate() {
                let (expr, key_params) = d.column_expr();
                selects.push(format!("toString({expr}) AS k{i}"));
                params.extend(key_params.into_iter().map(Param::Str));
            }
            selects.extend(metric_selects);
            let (scope, scope_params) = scope_predicate(env, Table::AgentEvents)?;
            params.extend(scope_params);
            Ok((
                format!(
                    "SELECT {}\nFROM agent_events\nWHERE {scope}{group_clause}",
                    selects.join(", ")
                ),
                params,
            ))
        }

        Audience::All => {
            // Placeholder order follows the statement: keys in the SELECT list,
            // the union in the FROM, the filter after both.
            let mut params = Vec::new();
            let mut selects = Vec::new();
            for (i, d) in dims.iter().enumerate() {
                let (expr, key_params) = d.column_expr();
                selects.push(format!("toString({expr}) AS k{i}"));
                params.extend(key_params.into_iter().map(Param::Str));
            }
            selects.extend(metric_selects);
            let (union, union_params) = union_projection(env);
            params.extend(union_params);
            let mut where_clause = String::new();
            if let Some((predicate, filter_params)) = compile_union_filters(env)? {
                where_clause = format!("\nWHERE {predicate}");
                params.extend(filter_params);
            }
            Ok((
                format!(
                    "SELECT {}\nFROM ({union}){where_clause}{group_clause}",
                    selects.join(", ")
                ),
                params,
            ))
        }
    }
}

/// The two arrays a row is read as.
fn projection(dims: usize, metrics: usize) -> String {
    let keys = if dims == 0 {
        "CAST([] AS Array(String))".to_string()
    } else {
        let names: Vec<String> = (0..dims).map(|i| format!("k{i}")).collect();
        format!("[{}]", names.join(", "))
    };
    let values: Vec<String> = (0..metrics)
        .map(|j| format!("toNullable(toFloat64(m{j}))"))
        .collect();
    format!("{keys} AS dims, [{}] AS vals", values.join(", "))
}

/// The `having` conditions as an outer `WHERE`, with their thresholds.
fn having_clause(spec: &ReportSpec) -> (String, Vec<Param>) {
    if spec.having.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut parts = Vec::with_capacity(spec.having.len());
    let mut params = Vec::with_capacity(spec.having.len());
    for h in &spec.having {
        // Validated: the metric is one of the report's.
        let j = spec
            .metrics
            .iter()
            .position(|m| *m == h.metric)
            .unwrap_or(0);
        parts.push(format!("m{j} {} ?", h.op.sql()));
        params.push(Param::F64(h.value));
    }
    (format!("\nWHERE {}", parts.join(" AND ")), params)
}

/// The `ORDER BY` terms: the requested ones, then every dimension ascending
/// so that a page boundary is stable.
fn order_clause(spec: &ReportSpec) -> String {
    let mut terms: Vec<String> = Vec::new();
    let mut used_dims: Vec<usize> = Vec::new();
    if spec.order_by.is_empty() {
        terms.push("m0 DESC".to_string());
    }
    for o in &spec.order_by {
        let dir = if o.desc { "DESC" } else { "ASC" };
        match &o.key {
            OrderKey::Metric(m) => {
                if let Some(j) = spec.metrics.iter().position(|x| x == m) {
                    terms.push(format!("m{j} {dir}"));
                }
            }
            OrderKey::Dimension(d) => {
                if let Some(i) = spec.dimensions.iter().position(|x| x == d) {
                    terms.push(format!("k{i} {dir}"));
                    used_dims.push(i);
                }
            }
        }
    }
    for i in 0..spec.dimensions.len() {
        if !used_dims.contains(&i) {
            terms.push(format!("k{i} ASC"));
        }
    }
    terms.join(", ")
}

/// One page of the report.
fn page_statement(
    env: &QueryEnvelope,
    spec: &ReportSpec,
    goal: Option<&GoalDef>,
) -> Result<(String, Vec<Param>)> {
    let (inner, mut params) = grouped(env, &spec.dimensions, &spec.metrics, goal)?;
    let (having, having_params) = having_clause(spec);
    params.extend(having_params);
    let sql = format!(
        "SELECT {proj}, toUInt64(count() OVER ()) AS row_count\nFROM ({inner}){having}\nORDER BY {order}\nLIMIT {limit} OFFSET {offset}",
        proj = projection(spec.dimensions.len(), spec.metrics.len()),
        order = order_clause(spec),
        limit = spec.limit.clamp(1, MAX_REPORT_LIMIT),
        offset = spec.offset.min(MAX_REPORT_OFFSET),
    );
    Ok((sql, params))
}

/// How many rows pass `having`, for a page past the end.
fn count_statement(
    env: &QueryEnvelope,
    spec: &ReportSpec,
    goal: Option<&GoalDef>,
) -> Result<(String, Vec<Param>)> {
    let (inner, mut params) = grouped(env, &spec.dimensions, &spec.metrics, goal)?;
    let (having, having_params) = having_clause(spec);
    params.extend(having_params);
    Ok((
        format!("SELECT toUInt64(count()) AS v\nFROM ({inner}){having}"),
        params,
    ))
}

/// The metrics over a whole window, ungrouped.
fn totals_statement(
    env: &QueryEnvelope,
    metrics: &[Metric],
    goal: Option<&GoalDef>,
) -> Result<(String, Vec<Param>)> {
    let (inner, params) = grouped(env, &[], metrics, goal)?;
    Ok((
        format!(
            "SELECT {}, toUInt64(1) AS row_count\nFROM ({inner})",
            projection(0, metrics.len())
        ),
        params,
    ))
}

/// The rows of `keys`, and only those, over another window.
///
/// The key tuples are bound, one placeholder per value. With no dimensions
/// there is one row, the whole window, and nothing to bind.
fn keys_statement(
    env: &QueryEnvelope,
    dims: &[Dimension],
    metrics: &[Metric],
    goal: Option<&GoalDef>,
    keys: &[Vec<String>],
) -> Result<(String, Vec<Param>)> {
    let (inner, mut params) = grouped(env, dims, metrics, goal)?;
    let mut sql = format!(
        "SELECT {}, toUInt64(0) AS row_count\nFROM ({inner})",
        projection(dims.len(), metrics.len())
    );
    if !dims.is_empty() && !keys.is_empty() {
        let names: Vec<String> = (0..dims.len()).map(|i| format!("k{i}")).collect();
        let slot = format!("({})", vec!["?"; dims.len()].join(", "));
        let slots = vec![slot; keys.len()].join(", ");
        sql.push_str(&format!("\nWHERE ({}) IN ({slots})", names.join(", ")));
        for tuple in keys {
            params.extend(tuple.iter().map(|v| Param::Str(v.clone())));
        }
    }
    Ok((sql, params))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::placeholder_count;
    use chrono::TimeZone;
    use micaforge_core::{Compare, Filter, FilterGroup, FilterNode, FilterOp, FilterValue};

    fn env(audience: Audience) -> QueryEnvelope {
        let range = micaforge_core::TimeRange::new(
            chrono::Utc.with_ymd_and_hms(2026, 8, 1, 0, 0, 0).unwrap(),
            chrono::Utc.with_ymd_and_hms(2026, 8, 8, 0, 0, 0).unwrap(),
            chrono_tz::UTC,
        );
        let mut env = QueryEnvelope::new(7, range);
        env.audience = audience;
        env.compare = Compare::None;
        env
    }

    fn dim(name: &str) -> Dimension {
        Dimension::parse(name).unwrap()
    }

    fn spec(dims: &[&str], metrics: &[Metric]) -> ReportSpec {
        ReportSpec {
            dimensions: dims.iter().map(|d| dim(d)).collect(),
            metrics: metrics.to_vec(),
            having: Vec::new(),
            order_by: Vec::new(),
            limit: 50,
            offset: 0,
            totals: false,
        }
    }

    fn balanced(sql: &str, params: &[Param]) {
        assert_eq!(
            placeholder_count(sql),
            params.len(),
            "placeholders and parameters disagree:\n{sql}"
        );
    }

    #[test]
    fn every_listed_metric_has_an_aggregate() {
        for audience in [Audience::Human, Audience::Agent, Audience::All] {
            for m in report_metrics(audience) {
                assert!(
                    metric_sql(audience, *m).is_some(),
                    "{m} for {}",
                    audience.as_str()
                );
            }
        }
        assert!(metric_sql(Audience::Human, Metric::AgentFetches).is_none());
        assert!(metric_sql(Audience::Agent, Metric::BounceRate).is_none());
        assert!(metric_sql(Audience::All, Metric::GapRatio).is_none());
    }

    #[test]
    fn a_human_report_groups_the_rollup_by_every_key() {
        let mut s = spec(
            &["channel", "props.plan"],
            &[Metric::Visitors, Metric::BounceRate],
        );
        s.having = vec![MetricFilter {
            metric: Metric::Visitors,
            op: MetricOp::Gt,
            value: 10.0,
        }];
        s.order_by = vec![ReportOrder {
            key: OrderKey::Metric(Metric::BounceRate),
            desc: false,
        }];
        s.offset = 20;
        let mut e = env(Audience::Human);
        e.filters = Some(FilterGroup::and(vec![FilterNode::Leaf(Filter::new(
            dim("country"),
            FilterOp::Is,
            FilterValue::One("PT".into()),
        ))]));
        let (sql, params) = page_statement(&e, &s, None).unwrap();
        balanced(&sql, &params);
        assert!(sql.contains("toString(bkey0) AS k0, toString(bkey1) AS k1"));
        assert!(sql.contains("GROUP BY k0, k1"));
        // A channel is the visit's, read off its first event; a property is
        // grouped by every value the session touched.
        assert!(sql.contains("argMin(bkey0_raw, key_at) AS bkey0"));
        assert!(sql.contains("GROUP BY site_id, session_id, bkey1"));
        assert!(!sql.contains("session_id, bkey0"));
        assert!(sql.contains("WHERE m0 > ?"));
        assert!(sql.contains("ORDER BY m1 ASC, k0 ASC, k1 ASC"));
        assert!(sql.contains("LIMIT 50 OFFSET 20"));
        assert!(sql.contains("count() OVER ()"));
        // The property key is bound first, the threshold last.
        assert_eq!(params.first(), Some(&Param::Str("plan".into())));
        assert_eq!(params.last(), Some(&Param::F64(10.0)));
        assert!(!sql.contains("'plan'"), "a key is never interpolated");
    }

    #[test]
    fn agent_and_union_reports_read_their_own_trace() {
        let s = spec(
            &["agent_id", "pathname"],
            &[Metric::AgentFetches, Metric::AgentBytes],
        );
        let (sql, params) = page_statement(&env(Audience::Agent), &s, None).unwrap();
        balanced(&sql, &params);
        assert!(sql.contains("FROM agent_events"));
        assert!(sql.contains("count() AS m0, sum(bytes) AS m1"));

        let s = spec(&["country"], &[Metric::Visitors, Metric::AgentFetches]);
        let mut e = env(Audience::All);
        e.filters = Some(FilterGroup::and(vec![FilterNode::Leaf(Filter::new(
            dim("pathname"),
            FilterOp::StartsWith,
            FilterValue::One("/docs".into()),
        ))]));
        let (sql, params) = page_statement(&e, &s, None).unwrap();
        balanced(&sql, &params);
        assert!(sql.contains("UNION ALL"));
        assert!(sql.contains("trimBoth(toString(country))"));
    }

    #[test]
    fn totals_and_comparison_statements_are_balanced() {
        let goal = GoalDef::parse(
            "g1",
            "Signed up",
            "event",
            r#"[{"dimension":"event_name","op":"is","value":"signup"}]"#,
            0,
        )
        .unwrap();
        let metrics = [
            Metric::Visitors,
            Metric::Conversions,
            Metric::ConversionRate,
        ];
        let (sql, params) = totals_statement(&env(Audience::Human), &metrics, Some(&goal)).unwrap();
        balanced(&sql, &params);
        assert!(sql.contains("CAST([] AS Array(String)) AS dims"));
        assert!(sql.contains("max(conv_hit) AS is_conversion"));

        let keys = vec![
            vec!["search".to_string(), "PT".to_string()],
            vec!["direct".to_string(), "".to_string()],
        ];
        let dims = [dim("channel"), dim("country")];
        let (sql, params) =
            keys_statement(&env(Audience::Human), &dims, &metrics, Some(&goal), &keys).unwrap();
        balanced(&sql, &params);
        assert!(sql.contains("WHERE (k0, k1) IN ((?, ?), (?, ?))"));
        assert_eq!(params.last(), Some(&Param::Str("".into())));
    }

    #[test]
    fn zero_dimensions_is_one_row() {
        let s = spec(&[], &[Metric::Visitors]);
        let (sql, params) = page_statement(&env(Audience::Human), &s, None).unwrap();
        balanced(&sql, &params);
        assert!(!sql.contains("GROUP BY k"));
        assert!(sql.contains("ORDER BY m0 DESC\n"));
    }

    #[test]
    fn validation_names_the_field_and_the_way_out() {
        let field = |e: Error| e.field().map(str::to_string);
        let human = Audience::Human;

        let s = spec(
            &["channel", "country", "browser", "os", "city"],
            &[Metric::Visitors],
        );
        assert_eq!(
            field(s.validate(human, false).unwrap_err()).as_deref(),
            Some("dimensions")
        );

        let s = spec(&["operator"], &[Metric::Visitors]);
        let err = s.validate(human, false).unwrap_err();
        assert_eq!(err.field(), Some("dimensions"));
        assert!(err.to_string().contains("use one of"));
        assert!(s.validate(Audience::Agent, false).is_ok());

        let s = spec(&["goal"], &[Metric::Visitors]);
        assert!(s.validate(human, false).is_err());

        let s = spec(&["channel"], &[]);
        assert!(s
            .validate(human, false)
            .unwrap_err()
            .to_string()
            .contains("visitors"));

        let s = spec(&["channel"], &[Metric::AgentFetches]);
        let err = s.validate(human, false).unwrap_err();
        assert_eq!(err.field(), Some("metrics"));
        assert!(err.to_string().contains("bounce_rate"));

        let s = spec(&["channel"], &[Metric::GapRatio]);
        assert!(s.validate(Audience::All, false).is_err());

        let s = spec(&["channel"], &[Metric::Conversions]);
        assert!(s.validate(human, false).is_err());
        assert!(s.validate(human, true).is_ok());

        let mut s = spec(&["channel"], &[Metric::Visitors]);
        s.having = vec![MetricFilter {
            metric: Metric::Pageviews,
            op: MetricOp::Gt,
            value: 1.0,
        }];
        assert_eq!(
            s.validate(human, false).unwrap_err().field(),
            Some("having")
        );

        let mut s = spec(&["channel"], &[Metric::Visitors]);
        s.order_by = vec![ReportOrder {
            key: OrderKey::Dimension(dim("country")),
            desc: true,
        }];
        let err = s.validate(human, false).unwrap_err();
        assert_eq!(err.field(), Some("order_by"));
        assert!(err.to_string().contains("channel, visitors"));

        assert!(MetricOp::parse(">=").is_ok());
        assert_eq!(
            MetricOp::parse("about").unwrap_err().field(),
            Some("having")
        );
    }

    #[test]
    fn an_absent_combination_reads_zero_counts_and_no_rates() {
        assert_eq!(
            absent(&[Metric::Visitors, Metric::BounceRate, Metric::Revenue]),
            vec![Some(0.0), None, Some(0.0)]
        );
        assert_eq!(
            clean(vec![Some(f64::NAN), Some(1.234), None]),
            vec![None, Some(1.23), None]
        );
    }
}
