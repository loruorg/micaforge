//! What a site's data actually holds: the event names, property keys, flag
//! keys, campaign tags, hostnames and agents seen, with counts.
//!
//! A report can be asked for any `props.<key>` or `flag.<key>`, and a filter
//! for any value, but nothing else says which of those exist on a given
//! site. A caller (often a model) that has to guess writes a filter that
//! matches nothing and reads the empty answer as a fact. This lists them,
//! from the data rather than from any declaration, over the envelope's window.
//!
//! The envelope's filters are not applied: the question is what the site has,
//! not what one slice of it has, and a filter naming a human-only dimension
//! would refuse the agent half.

use chrono::{DateTime, Utc};
use clickhouse::Row;
use micaforge_core::{QueryEnvelope, Result, Table};
use micaforge_store::Ch;
use serde::{Deserialize, Serialize};

use crate::exec::{fetch_all, fetch_optional, ms_to_opt_dt};
use crate::sql::{scope_predicate, Param};

/// Most entries on each list.
const MAX_TOP_N: u32 = 200;

/// Most values listed under one property key.
const PROP_TOP_VALUES: u32 = 5;

/// Longest property value returned, in characters. A value is an example,
/// and a serialised object can be any size.
const MAX_VALUE_CHARS: u32 = 120;

/// A name and how often it was seen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedCount {
    /// The value, exactly as stored.
    pub name: String,
    /// How often. What is counted is stated on each list.
    pub count: u64,
}

/// One custom-event property key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropKey {
    /// The key, usable as the dimension `props.<key>`.
    pub key: String,
    /// Custom events that carried it.
    pub events: u64,
    /// Distinct values it took.
    pub values: u64,
    /// Its most frequent values, with how many events carried each. A JSON
    /// string is unquoted; anything else keeps its JSON spelling.
    pub top_values: Vec<NamedCount>,
}

/// The UTM values seen, each counted in sessions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UtmValues {
    /// `utm_source`.
    pub source: Vec<NamedCount>,
    /// `utm_medium`.
    pub medium: Vec<NamedCount>,
    /// `utm_campaign`.
    pub campaign: Vec<NamedCount>,
    /// `utm_term`.
    pub term: Vec<NamedCount>,
    /// `utm_content`.
    pub content: Vec<NamedCount>,
}

/// What a site's data holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    /// The site's earliest event, over all time. `None` for a site with none
    /// (an empty `min` reads as the epoch, which is taken as none).
    pub first_seen: Option<DateTime<Utc>>,
    /// The site's latest event, over all time.
    pub last_seen: Option<DateTime<Utc>>,
    /// Events of every kind in the window.
    pub events: u64,
    /// Named-agent fetches in the window.
    pub agent_fetches: u64,
    /// Custom event names, counted in events.
    pub event_names: Vec<NamedCount>,
    /// Custom-event property keys, most used first.
    pub props: Vec<PropKey>,
    /// Feature-flag keys exposed on hits, counted in events. Usable as
    /// `flag.<key>`.
    pub flags: Vec<NamedCount>,
    /// Campaign tags.
    pub utm: UtmValues,
    /// Hostnames, counted in sessions.
    pub hostnames: Vec<NamedCount>,
    /// Named agents, counted in fetches.
    pub agents: Vec<NamedCount>,
}

#[derive(Debug, Row, Deserialize)]
struct RangeRow {
    first: i64,
    last: i64,
}

#[derive(Debug, Row, Deserialize)]
struct CountRow {
    v: u64,
}

#[derive(Debug, Row, Deserialize)]
struct NamedRow {
    name: String,
    n: u64,
}

#[derive(Debug, Row, Deserialize)]
struct KeyRow {
    key: String,
    events: u64,
    distinct_values: u64,
}

#[derive(Debug, Row, Deserialize)]
struct KeyValueRow {
    key: String,
    value: String,
    n: u64,
}

#[derive(Debug, Row, Deserialize)]
struct FieldRow {
    field: String,
    name: String,
    n: u64,
}

/// The custom-event property pairs, one row per `(key, value)` per event.
///
/// The same walk `event_properties` does, over every custom event rather than
/// one name.
fn prop_pairs(scope: &str) -> String {
    format!(
        "SELECT tupleElement(kv, 1) AS k,
         if(startsWith(tupleElement(kv, 2), '\"'),
            JSONExtractString(tupleElement(kv, 2)),
            tupleElement(kv, 2)) AS v
  FROM events
  ARRAY JOIN JSONExtractKeysAndValuesRaw(toJSONString(props)) AS kv
  WHERE {scope} AND kind = 'custom'"
    )
}

/// What one site's data holds, over the envelope's window; `first_seen` and
/// `last_seen` over all time. `top_n` bounds every list (1 to 200).
pub async fn catalog(ch: &Ch, env: &QueryEnvelope, top_n: u32) -> Result<Catalog> {
    let top_n = top_n.clamp(1, MAX_TOP_N);
    let mut env = env.clone();
    env.filters = None;
    let (scope, scope_params) = scope_predicate(&env, Table::Events)?;
    let (agent_scope, agent_params) = scope_predicate(&env, Table::AgentEvents)?;
    let site = [Param::U16(env.site)];

    let range = fetch_optional::<RangeRow>(
        ch,
        "catalog_range",
        "SELECT toUnixTimestamp64Milli(min(timestamp)) AS first, \
                toUnixTimestamp64Milli(max(timestamp)) AS last \
         FROM events WHERE site_id = ?",
        &site,
    )
    .await?;

    let events = fetch_optional::<CountRow>(
        ch,
        "catalog_events",
        &format!("SELECT toUInt64(count()) AS v FROM events WHERE {scope}"),
        &scope_params,
    )
    .await?
    .map(|r| r.v)
    .unwrap_or(0);

    let agent_fetches = fetch_optional::<CountRow>(
        ch,
        "catalog_agent_fetches",
        &format!("SELECT toUInt64(count()) AS v FROM agent_events WHERE {agent_scope}"),
        &agent_params,
    )
    .await?
    .map(|r| r.v)
    .unwrap_or(0);

    let event_names = named(
        ch,
        "catalog_event_names",
        &format!(
            "SELECT event_name AS name, toUInt64(count()) AS n FROM events
WHERE {scope} AND kind = 'custom' AND event_name != ''
GROUP BY name ORDER BY n DESC, name ASC LIMIT {top_n}"
        ),
        &scope_params,
    )
    .await?;

    let keys = fetch_all::<KeyRow>(
        ch,
        "catalog_prop_keys",
        &format!(
            "SELECT k AS key, toUInt64(count()) AS events, toUInt64(uniq(v)) AS distinct_values
FROM ({pairs})
GROUP BY key ORDER BY events DESC, key ASC LIMIT {top_n}",
            pairs = prop_pairs(&scope)
        ),
        &scope_params,
    )
    .await?;
    let values = if keys.is_empty() {
        Vec::new()
    } else {
        fetch_all::<KeyValueRow>(
            ch,
            "catalog_prop_values",
            &format!(
                "SELECT k AS key, substringUTF8(v, 1, {MAX_VALUE_CHARS}) AS value, toUInt64(count()) AS n
FROM ({pairs})
GROUP BY key, value ORDER BY n DESC, key ASC, value ASC
LIMIT {PROP_TOP_VALUES} BY key",
                pairs = prop_pairs(&scope)
            ),
            &scope_params,
        )
        .await?
    };
    let props = keys
        .into_iter()
        .map(|k| PropKey {
            top_values: values
                .iter()
                .filter(|v| v.key == k.key)
                .map(|v| NamedCount {
                    name: v.value.clone(),
                    count: v.n,
                })
                .collect(),
            key: k.key,
            events: k.events,
            values: k.distinct_values,
        })
        .collect();

    let flags = named(
        ch,
        "catalog_flags",
        &format!(
            "SELECT arrayJoin(mapKeys(flags)) AS name, toUInt64(count()) AS n FROM events
WHERE {scope}
GROUP BY name ORDER BY n DESC, name ASC LIMIT {top_n}"
        ),
        &scope_params,
    )
    .await?;

    let tags = fetch_all::<FieldRow>(
        ch,
        "catalog_utm",
        &format!(
            "SELECT field, name, toUInt64(uniq(session_id)) AS n
FROM events
ARRAY JOIN
  ['source', 'medium', 'campaign', 'term', 'content'] AS field,
  [toString(utm_source), toString(utm_medium), toString(utm_campaign),
   toString(utm_term), toString(utm_content)] AS name
WHERE {scope} AND name != ''
GROUP BY field, name ORDER BY n DESC, field ASC, name ASC
LIMIT {top_n} BY field"
        ),
        &scope_params,
    )
    .await?;
    let utm_of = |field: &str| -> Vec<NamedCount> {
        tags.iter()
            .filter(|t| t.field == field)
            .map(|t| NamedCount {
                name: t.name.clone(),
                count: t.n,
            })
            .collect()
    };
    let utm = UtmValues {
        source: utm_of("source"),
        medium: utm_of("medium"),
        campaign: utm_of("campaign"),
        term: utm_of("term"),
        content: utm_of("content"),
    };

    let hostnames = named(
        ch,
        "catalog_hostnames",
        &format!(
            "SELECT toString(hostname) AS name, toUInt64(uniq(session_id)) AS n FROM events
WHERE {scope} AND hostname != ''
GROUP BY name ORDER BY n DESC, name ASC LIMIT {top_n}"
        ),
        &scope_params,
    )
    .await?;

    let agents = named(
        ch,
        "catalog_agents",
        &format!(
            "SELECT toString(agent_id) AS name, toUInt64(count()) AS n FROM agent_events
WHERE {agent_scope}
GROUP BY name ORDER BY n DESC, name ASC LIMIT {top_n}"
        ),
        &agent_params,
    )
    .await?;

    Ok(Catalog {
        first_seen: range.as_ref().and_then(|r| ms_to_opt_dt(r.first)),
        last_seen: range.as_ref().and_then(|r| ms_to_opt_dt(r.last)),
        events,
        agent_fetches,
        event_names,
        props,
        flags,
        utm,
        hostnames,
        agents,
    })
}

/// A `(name, n)` list.
async fn named(ch: &Ch, report: &str, sql: &str, params: &[Param]) -> Result<Vec<NamedCount>> {
    Ok(fetch_all::<NamedRow>(ch, report, sql, params)
        .await?
        .into_iter()
        .map(|r| NamedCount {
            name: r.name,
            count: r.n,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::placeholder_count;

    #[test]
    fn property_pairs_bind_only_the_scope() {
        let sql = prop_pairs("site_id = ? AND timestamp >= ?");
        assert_eq!(placeholder_count(&sql), 2);
        assert!(sql.contains("kind = 'custom'"));
        assert!(sql.contains("ARRAY JOIN JSONExtractKeysAndValuesRaw(toJSONString(props))"));
    }
}
