//! One function per "Analytics read" endpoint in `docs/CONTRACT.md` §3.3.
//!
//! Every function takes `(&Ch, &QueryEnvelope, ..)` and returns a
//! serde-serialisable result. Nothing here reads Postgres: a goal, a funnel and
//! a segment are configuration, and the caller passes them in already loaded.
//! That keeps the engine testable against ClickHouse alone and keeps the HTTP
//! layer the only place that knows what a site's configuration is.
//!
//! ## Filtering and the session rollup
//!
//! Reports that mix event-scoped and session-scoped numbers do not read
//! `sessions_mv`. The stored rollup carries no `event_name`, no `props.*` and no
//! `page_title`, so it cannot answer a filtered question at all. Instead these
//! reports rebuild the rollup from the filtered event stream with
//! [`crate::sql::sessions_subquery`], under the rollup's own column names, and
//! then apply [`micaforge_core::Metric::select_expr`] to it unchanged. A number
//! is either measured over exactly the rows the filter left, or it is not
//! reported.

mod behaviour;
mod catalog;
mod content;
mod copies;
mod diagnostics;
mod frustration;
pub(crate) mod overview;
mod people;
mod profiles;
mod report;
mod sampling;

pub use behaviour::{
    event_properties, events, funnel, funnel_breakdown, goals, journeys, retention, Cohort,
    EventProperty, EventRowAgg, Funnel, FunnelBreakdownRow, FunnelStep, GoalRow, Journey, Link,
    Node, PropValue, Retention,
};
pub use catalog::{catalog, Catalog, NamedCount, PropKey, UtmValues};
pub use content::{
    breakdown, devices, locations, pages, sources, BreakdownRow, CampaignRow, ChannelRow,
    DeviceRow, Devices, GeoRow, Locations, PageRow, SourceRow, SourcesTree,
};
pub use copies::{copies, CopiedBlock, CopiedPage, Copies};
pub use diagnostics::{
    error_detail, error_facets, error_groups, error_totals, errors, performance, ErrorDetail,
    ErrorFacet, ErrorFacets, ErrorGroup, ErrorNarrow, ErrorSession, ErrorTotals, PerfRating,
    PerfRow,
};
pub use frustration::{
    frustration, AbandonedForm, FrustratedElement, FrustratedPage, Frustration, LastField,
};
pub use overview::{
    first_hit, overview, realtime, realtime_over, timeseries, Bucket, LiveAgent, LiveRow, Overview,
    OverviewDelta, Realtime, RecentHit, Series,
};
pub use people::{
    recorded_sessions, session_detail, session_hits, sessions, visitor_detail, visitors, Hit,
    SessionDetail, SessionRow, VisitorDetail, VisitorRow,
};
pub use profiles::{
    profile, search_profiles, AnonymousSession, LinkedVisitor, Profile, ProfileHit, TraitChange,
    MIN_QUERY,
};
pub use report::{
    report, report_metrics, MetricFilter, MetricOp, OrderKey, Report, ReportOrder, ReportRow,
    ReportSpec, MAX_REPORT_DIMENSIONS, MAX_REPORT_METRICS,
};
pub use sampling::{sampling, Sampling};

use micaforge_core::{
    Dimension, Error, Filter, FilterGroup, FilterNode, FilterOp, FilterValue, Result, Table,
};
use serde::{Deserialize, Serialize};

use crate::sql::{compile_filter_group, guard_match_pattern, Param};

// ---------------------------------------------------------------------------
// Goal definitions
// ---------------------------------------------------------------------------

/// What kind of event can satisfy a goal.
///
/// The kind is not decoration: it decides which slice of the event stream is
/// even eligible, before the goal's own conditions narrow it. A `path` goal that
/// matched a custom event named `/pricing` would be a bug nobody would ever spot
/// in the numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalKind {
    /// A pageview whose path matches.
    Path,
    /// A custom event.
    Event,
    /// A click on a link leaving the site.
    Outbound,
    /// A file download.
    File,
    /// Any event carrying revenue.
    Revenue,
}

impl GoalKind {
    /// The wire spelling, matching the `goals.kind` check constraint.
    pub fn as_str(&self) -> &'static str {
        match self {
            GoalKind::Path => "path",
            GoalKind::Event => "event",
            GoalKind::Outbound => "outbound",
            GoalKind::File => "file",
            GoalKind::Revenue => "revenue",
        }
    }

    /// Parse the wire spelling.
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim() {
            "path" => Ok(GoalKind::Path),
            "event" => Ok(GoalKind::Event),
            "outbound" => Ok(GoalKind::Outbound),
            "file" => Ok(GoalKind::File),
            "revenue" => Ok(GoalKind::Revenue),
            other => Err(Error::validation(
                "kind",
                format!("unknown goal kind `{other}`"),
            )),
        }
    }

    /// The predicate that selects the events this kind of goal can be met by.
    pub fn base_predicate(&self) -> &'static str {
        match self {
            GoalKind::Path => "kind = 'pageview'",
            GoalKind::Event => "kind = 'custom'",
            GoalKind::Outbound => "kind = 'outbound'",
            GoalKind::File => "kind = 'file_download'",
            GoalKind::Revenue => "isNotNull(revenue) AND revenue > 0",
        }
    }
}

/// A goal, as the query engine needs it.
///
/// Deliberately not the Postgres row. The `goals` table stores `conditions` as
/// jsonb and the id as a UUID; this is the parsed, engine-ready form, so the
/// query crate never depends on how identity and configuration happen to be
/// stored. [`GoalDef::parse`] is the one-line bridge for the handler.
#[derive(Debug, Clone)]
pub struct GoalDef {
    /// Opaque identifier, echoed back on the row.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The rules, any one of which converts. One for a configured goal; one per
    /// goal for [`GoalDef::any_of`].
    rules: Vec<GoalRule>,
    /// Monetary value of one conversion, in minor units. Used when the events
    /// themselves carry no revenue.
    pub value_cents: i64,
}

/// One goal's rule: the slice of the stream its kind makes eligible, narrowed
/// by its conditions.
#[derive(Debug, Clone)]
struct GoalRule {
    kind: GoalKind,
    conditions: FilterGroup,
}

impl GoalDef {
    /// Build from the columns of a `goals` row.
    ///
    /// `conditions` accepts both filter forms from `docs/CONTRACT.md` §3.2: the
    /// flat array and the `{logic, filters}` group. An empty or null jsonb means
    /// "every event of this kind counts", which is what a bare revenue goal is.
    pub fn parse(
        id: impl Into<String>,
        name: impl Into<String>,
        kind: &str,
        conditions: &str,
        value_cents: i64,
    ) -> Result<Self> {
        let trimmed = conditions.trim();
        let conditions = if trimmed.is_empty() || trimmed == "null" {
            FilterGroup::default()
        } else {
            micaforge_core::filters::parse_filters(trimmed)?
        };
        Ok(GoalDef {
            id: id.into(),
            name: name.into(),
            rules: vec![GoalRule {
                kind: GoalKind::parse(kind)?,
                conditions,
            }],
            value_cents,
        })
    }

    /// A goal met by meeting any of `goals`: what "converted" means for a site
    /// with several goals. A visitor who met three of them is one converting
    /// visitor here, so its rate never passes 100%. No goals never converts.
    pub fn any_of(goals: &[GoalDef]) -> Self {
        GoalDef {
            id: "any".to_string(),
            name: "Any goal".to_string(),
            rules: goals.iter().flat_map(|g| g.rules.iter().cloned()).collect(),
            value_cents: 0,
        }
    }

    /// The predicate that is true for an event row satisfying this goal.
    pub fn predicate(&self) -> Result<(String, Vec<Param>)> {
        let mut parts = Vec::with_capacity(self.rules.len());
        let mut params = Vec::new();
        for rule in &self.rules {
            let base = rule.kind.base_predicate();
            match compile_filter_group(&rule.conditions, Table::Events)? {
                Some((sql, p)) => {
                    parts.push(format!("(({base}) AND {sql})"));
                    params.extend(p);
                }
                None => parts.push(format!("({base})")),
            }
        }
        Ok(match parts.len() {
            0 => ("(0)".to_string(), params),
            1 => (parts.remove(0), params),
            _ => (format!("({})", parts.join(" OR ")), params),
        })
    }
}

/// One step of a funnel.
///
/// A step is a condition on a single event, exactly like a goal's conditions,
/// because a funnel is a sequence of things that happened and not a sequence of
/// pages. That is what lets a step be "signed up" and the next one be "opened
/// the editor" rather than forcing everything through a URL.
#[derive(Debug, Clone)]
pub struct FunnelStepDef {
    /// Label shown on the chart.
    pub label: String,
    /// The condition that satisfies this step.
    pub conditions: FilterGroup,
}

impl FunnelStepDef {
    /// Build from one element of a `funnels.steps` jsonb array.
    pub fn parse(label: impl Into<String>, conditions: &str) -> Result<Self> {
        let trimmed = conditions.trim();
        let conditions = if trimmed.is_empty() || trimmed == "null" {
            FilterGroup::default()
        } else {
            micaforge_core::filters::parse_filters(trimmed)?
        };
        Ok(FunnelStepDef {
            label: label.into(),
            conditions,
        })
    }

    /// Build a step from what a caller can say without a saved funnel: a path
    /// pattern, an event name, extra filters, or any mix of the three, which
    /// must all hold on the same event.
    ///
    /// The path is a glob where `*` stands for anything: `/pricing` is that
    /// page, `/blog/*` starts with `/blog/`, `*.pdf` ends with `.pdf`, `*docs*`
    /// contains `docs`, and `/a/*/b` is an anchored pattern. `index` is the
    /// step's 0-based position, used to name the field in a refusal.
    pub fn adhoc(
        index: usize,
        label: Option<&str>,
        path: Option<&str>,
        event: Option<&str>,
        filters: Option<FilterGroup>,
    ) -> Result<Self> {
        let field = format!("steps.{index}");
        let path = path.map(str::trim).filter(|p| !p.is_empty());
        let event = event.map(str::trim).filter(|e| !e.is_empty());
        let filters = filters.filter(|g| !g.is_empty());

        let mut nodes = Vec::new();
        if let Some(pattern) = path {
            let filter = path_filter(pattern).map_err(|e| match e {
                Error::Validation { message, .. } => {
                    Error::validation(field.as_str(), format!("path `{pattern}`: {message}"))
                }
                other => other,
            })?;
            nodes.push(FilterNode::Leaf(filter));
        }
        if let Some(name) = event {
            nodes.push(FilterNode::Leaf(Filter::new(
                Dimension::EventName,
                FilterOp::Is,
                FilterValue::One(name.to_string()),
            )));
        }
        if let Some(group) = filters {
            group.validate()?;
            nodes.push(FilterNode::Group(group));
        }
        if nodes.is_empty() {
            return Err(Error::validation(
                field,
                "this step matches nothing; give a path, an event or filters",
            ));
        }

        let label = label
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .or(path)
            .or(event)
            .map(str::to_string)
            .unwrap_or_else(|| format!("Step {}", index + 1));
        Ok(FunnelStepDef {
            label,
            conditions: FilterGroup::and(nodes),
        })
    }

    /// The predicate for this step.
    ///
    /// A step with no conditions would be true for every row, which would make
    /// the funnel report a straight line and hide the misconfiguration. It is
    /// refused instead.
    pub fn predicate(&self) -> Result<(String, Vec<Param>)> {
        match compile_filter_group(&self.conditions, Table::Events)? {
            Some((sql, params)) => Ok((sql, params)),
            None => Err(Error::validation(
                "steps",
                format!("funnel step `{}` has no conditions", self.label),
            )),
        }
    }
}

/// A path glob as one filter on `pathname`. See [`FunnelStepDef::adhoc`].
fn path_filter(pattern: &str) -> Result<Filter> {
    let leaf = |op: FilterOp, value: &str| {
        Ok(Filter::new(
            Dimension::Pathname,
            op,
            FilterValue::One(value.to_string()),
        ))
    };
    if !pattern.contains('*') {
        return leaf(FilterOp::Is, pattern);
    }
    let inner = pattern.trim_matches('*');
    if inner.is_empty() {
        return Err(Error::validation(
            "path",
            "`*` alone matches every page; leave the path out instead",
        ));
    }
    let leading = pattern.starts_with('*');
    let trailing = pattern.ends_with('*');
    if !inner.contains('*') {
        return match (leading, trailing) {
            (true, true) => leaf(FilterOp::Contains, inner),
            (false, true) => leaf(FilterOp::StartsWith, inner),
            (true, false) => leaf(FilterOp::EndsWith, inner),
            (false, false) => leaf(FilterOp::Is, inner),
        };
    }
    // A star inside the pattern: an anchored RE2 expression, every other
    // character escaped so that a `.` or a `?` in a path means itself.
    let regex = pattern
        .split('*')
        .map(regex_escape)
        .collect::<Vec<_>>()
        .join(".*");
    let regex = format!("^{regex}$");
    guard_match_pattern(&regex)?;
    leaf(FilterOp::Matches, &regex)
}

/// Escape every RE2 metacharacter in a literal.
fn regex_escape(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len());
    for c in literal.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A visitor who met two goals is one converting visitor: the site's
    /// goals are one predicate joined by OR, never a sum of rates.
    #[test]
    fn any_goal_is_one_predicate() {
        let a = GoalDef::parse(
            "a",
            "Signed up",
            "event",
            r#"[{"dimension":"event_name","op":"is","value":"signup"}]"#,
            0,
        )
        .unwrap();
        let b = GoalDef::parse(
            "b",
            "Pricing",
            "path",
            r#"{"logic":"and","filters":[{"dimension":"pathname","op":"is","value":"/pricing"}]}"#,
            0,
        )
        .unwrap();
        let (sql, params) = GoalDef::any_of(&[a, b]).predicate().unwrap();
        assert!(sql.contains(" OR "), "{sql}");
        assert!(
            sql.contains("kind = 'custom'") && sql.contains("kind = 'pageview'"),
            "{sql}"
        );
        assert_eq!(params.len(), 2);

        let (none, params) = GoalDef::any_of(&[]).predicate().unwrap();
        assert_eq!(none, "(0)");
        assert!(params.is_empty());
    }

    fn leaf_of(step: &FunnelStepDef) -> &Filter {
        match &step.conditions.filters[0] {
            FilterNode::Leaf(f) => f,
            FilterNode::Group(_) => panic!("a leaf"),
        }
    }

    #[test]
    fn a_path_glob_becomes_the_narrowest_operator() {
        let cases = [
            ("/pricing", FilterOp::Is, "/pricing"),
            ("/blog/*", FilterOp::StartsWith, "/blog/"),
            ("*.pdf", FilterOp::EndsWith, ".pdf"),
            ("*docs*", FilterOp::Contains, "docs"),
            ("/a/*/b?", FilterOp::Matches, "^/a/.*/b\\?$"),
        ];
        for (glob, op, value) in cases {
            let step = FunnelStepDef::adhoc(0, None, Some(glob), None, None).unwrap();
            let f = leaf_of(&step);
            assert_eq!(f.op, op, "{glob}");
            assert_eq!(f.value, FilterValue::One(value.into()), "{glob}");
            assert_eq!(step.label, glob);
            assert!(step.predicate().is_ok());
        }
    }

    #[test]
    fn a_step_needs_something_to_match() {
        let err = FunnelStepDef::adhoc(2, None, Some("  "), None, None).unwrap_err();
        assert_eq!(err.field(), Some("steps.2"));
        let err = FunnelStepDef::adhoc(1, None, Some("**"), None, None).unwrap_err();
        assert_eq!(err.field(), Some("steps.1"));

        let step =
            FunnelStepDef::adhoc(0, Some("Signed up"), Some("/thanks"), Some("signup"), None)
                .unwrap();
        assert_eq!(step.label, "Signed up");
        assert_eq!(step.conditions.filters.len(), 2);
        let (sql, params) = step.predicate().unwrap();
        assert!(sql.contains("pathname") && sql.contains("event_name"));
        assert_eq!(params.len(), 2);

        let step = FunnelStepDef::adhoc(3, None, None, Some("checkout"), None).unwrap();
        assert_eq!(step.label, "checkout");
    }
}
