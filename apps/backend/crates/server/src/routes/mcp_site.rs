//! MCP reads about a site itself: what its data holds and how it is set up.
//!
//! - `get_site_schema`: the event names, `props.<key>` keys, flag keys, UTM
//!   values, hostnames and agents a site's data actually holds, with counts,
//!   plus its goals with their conversions, so a model can build a valid
//!   report without guessing ([`stats::catalog`]).
//! - `get_site_details`: domain, timezone, settings, goals, funnels, segments
//!   and how long data is kept. Never the ingest key or any other secret.
//! - `list_goals`, `list_funnels`, `list_segments`: the saved configuration,
//!   in the shapes `GET /api/goals`, `/api/funnels` and `/api/segments` give.
//!
//! Site-scoped: [`super::mcp`] authorises the site before [`call`] is asked.

use micaforge_core::Result;
use micaforge_query::stats::{self, GoalDef};
use micaforge_store::models::sites::Site;
use micaforge_store::models::{funnels, goals, segments};
use serde_json::{json, Map, Value};

use super::agents::json_body;
use super::config_objects::{funnel_json, goal_json, segment_json};
use super::mcp::envelope_from_args;
use crate::state::AppState;

/// Rows on each schema list when the call does not say.
const DEFAULT_TOP: u64 = 50;

/// Settings keys never shown: a sealed secret or anything named like one.
const SECRET_MARKS: [&str; 5] = ["sealed", "secret", "token", "password", "ingest_key"];

/// This module's tools.
pub fn tools() -> Vec<Value> {
    let site = json!({ "type": "integer", "minimum": 1, "maximum": 65535, "description": "Numeric site id, from `list_sites`." });
    let named = json!({ "type": "array", "items": { "type": "object", "properties": {
        "name": { "type": "string" }, "count": { "type": "integer" } } } });
    let list_tool = |name: &str, title: &str, description: &str, key: &str| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": {
                "type": "object",
                "properties": { "site": site },
                "required": ["site"],
                "additionalProperties": false
            },
            "outputSchema": {
                "type": "object",
                "properties": { key: { "type": "array", "items": { "type": "object" } } },
                "required": [key]
            }
        })
    };
    vec![
        json!({
            "name": "get_site_schema",
            "title": "Site data schema",
            "description": "What a site's data actually holds, with counts over the window \
        (default 30d): custom event names, `props.<key>` keys with their top values, feature-flag \
        keys (`flag.<key>`), UTM sources, mediums, campaigns, terms and contents, hostnames, named \
        agents, the goals with their conversions, and the first and last event ever recorded. Call it \
        before building a filter or a report on custom events, properties, flags or campaigns, so no \
        name is guessed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "site": site,
                    "range": { "type": "string", "description": "The window counted, such as 7d, 30d or 90d. Default 30d." },
                    "start": { "type": "string", "description": "ISO-8601 start, instead of `range`." },
                    "end": { "type": "string", "description": "ISO-8601 end, with `start`." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": DEFAULT_TOP, "description": "Most values on each list." }
                },
                "required": ["site"],
                "additionalProperties": false
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "window": { "type": "object" },
                    "first_seen": { "type": ["string", "null"] },
                    "last_seen": { "type": ["string", "null"] },
                    "events": { "type": "integer" },
                    "agent_fetches": { "type": "integer" },
                    "event_names": named,
                    "props": { "type": "array", "items": { "type": "object", "properties": {
                        "key": { "type": "string" }, "events": { "type": "integer" },
                        "values": { "type": "integer" }, "top_values": named } } },
                    "flags": named,
                    "utm": { "type": "object" },
                    "hostnames": named,
                    "agents": named,
                    "goals": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["events", "event_names", "props", "flags", "utm", "goals"]
            }
        }),
        json!({
            "name": "get_site_details",
            "title": "Site details",
            "description": "How a site is set up: name, domain, timezone, whether its dashboard \
        is public, its tracking settings, goals, saved funnels and segments, and how long its events \
        and recordings are kept. Never a key or a secret.",
            "inputSchema": {
                "type": "object",
                "properties": { "site": site },
                "required": ["site"],
                "additionalProperties": false
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "site": { "type": "integer" },
                    "name": { "type": "string" },
                    "domain": { "type": "string" },
                    "timezone": { "type": "string" },
                    "public": { "type": "boolean" },
                    "created_at": { "type": "string" },
                    "settings": { "type": "object" },
                    "goals": { "type": "array" },
                    "funnels": { "type": "array" },
                    "segments": { "type": "array" },
                    "retention": { "type": "object", "properties": {
                        "events_days": { "type": ["integer", "null"] },
                        "recordings_days": { "type": ["integer", "null"] } } }
                },
                "required": ["site", "name", "domain", "timezone", "goals", "funnels", "retention"]
            }
        }),
        list_tool(
            "list_goals",
            "Goals",
            "The site's goals: id, name, kind (path, event, outbound, file, revenue), the \
conditions that define each, and its value. Use a goal's id or name as `goal` in `run_report` \
for conversions; `get_goal_conversions` counts them.",
            "goals",
        ),
        list_tool(
            "list_funnels",
            "Saved funnels",
            "The site's saved funnels: id, name, steps and conversion window. Pass an id as \
`funnel` to `run_funnel_report`.",
            "funnels",
        ),
        list_tool(
            "list_segments",
            "Saved segments",
            "The site's saved segments: id, name and the filters that define each. A \
segment's `filters` can be passed as `filters` to any report tool.",
            "segments",
        ),
    ]
}

/// Run one of this module's tools on an authorised site, or `None` for a name
/// it does not own.
pub async fn call(st: &AppState, site: &Site, name: &str, args: &Value) -> Option<Result<Value>> {
    let done = match name {
        "get_site_schema" => schema(st, site, args).await,
        "get_site_details" => details(st, site).await,
        "list_goals" => goals_of(st, site).await.map(|g| json!({ "goals": g })),
        "list_funnels" => funnels_of(st, site).await.map(|f| json!({ "funnels": f })),
        "list_segments" => segments_of(st, site)
            .await
            .map(|s| json!({ "segments": s })),
        _ => return None,
    };
    Some(done)
}

/// `get_site_schema`.
async fn schema(st: &AppState, site: &Site, args: &Value) -> Result<Value> {
    let top = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TOP)
        .clamp(1, 200) as u32;
    let mut args = args.clone();
    if let Some(map) = args.as_object_mut() {
        // "What does this site have" means recently, not today.
        if !map.contains_key("range") && !map.contains_key("start") {
            map.insert("range".into(), json!("30d"));
        }
        // `limit` here is the length of each list, not a page.
        map.remove("limit");
    }
    let env = envelope_from_args(site, &args)?;
    let catalog = stats::catalog(&st.ch, &env, top).await?;

    let configured = goals::list(&st.pg, site.id).await?;
    let defs = configured
        .iter()
        .map(|g| {
            GoalDef::parse(
                g.id.to_string(),
                g.name.clone(),
                &g.kind,
                &g.conditions.to_string(),
                g.value_cents,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let conversions = stats::goals(&st.ch, &env, &defs).await?;
    let goals: Vec<Value> = configured
        .iter()
        .zip(conversions.iter())
        .map(|(goal, row)| {
            json!({
                "id": goal.id,
                "name": goal.name,
                "kind": goal.kind,
                "conversions": row.conversions,
            })
        })
        .collect();

    let mut body = json_body(&catalog)?;
    body["window"] = json!({ "start": env.range.start, "end": env.range.end });
    body["goals"] = Value::Array(goals);
    Ok(body)
}

/// `get_site_details`.
async fn details(st: &AppState, site: &Site) -> Result<Value> {
    let days = |d: u32| if d == 0 { Value::Null } else { json!(d) };
    Ok(json!({
        "site": site.site_id_u16(),
        "name": site.name,
        "domain": site.domain,
        "timezone": site.timezone,
        "public": site.public,
        "created_at": site.created_at,
        "settings": public_settings(&site.settings),
        "goals": goals_of(st, site).await?,
        "funnels": funnels_of(st, site).await?,
        "segments": segments_of(st, site).await?,
        // `null` events days is "kept forever", the install's `0`.
        "retention": {
            "events_days": days(st.cfg.retention_days),
            "recordings_days": days(st.cfg.replay_retention_days),
        },
    }))
}

/// A site's settings without anything secret.
fn public_settings(settings: &Value) -> Value {
    let Some(object) = settings.as_object() else {
        return json!({});
    };
    let kept: Map<String, Value> = object
        .iter()
        .filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            !SECRET_MARKS.iter().any(|mark| key.contains(mark))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Value::Object(kept)
}

/// The site's goals, without the internal site UUID.
async fn goals_of(st: &AppState, site: &Site) -> Result<Vec<Value>> {
    let rows = goals::list(&st.pg, site.id).await?;
    Ok(rows.iter().map(|g| without_site(goal_json(g))).collect())
}

/// The site's saved funnels.
async fn funnels_of(st: &AppState, site: &Site) -> Result<Vec<Value>> {
    let rows = funnels::list(&st.pg, site.id).await?;
    Ok(rows.iter().map(|f| without_site(funnel_json(f))).collect())
}

/// The site's saved segments.
async fn segments_of(st: &AppState, site: &Site) -> Result<Vec<Value>> {
    let rows = segments::list(&st.pg, site.id).await?;
    Ok(rows.iter().map(|s| without_site(segment_json(s))).collect())
}

/// Drop the internal site UUID: a tool caller knows the site by its number.
fn without_site(mut row: Value) -> Value {
    if let Some(object) = row.as_object_mut() {
        object.remove("site_id");
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_never_carry_a_secret() {
        let shown = public_settings(&json!({
            "ingest_key_sealed": "abc",
            "webhook_secret": "x",
            "api_token": "y",
            "exclude": ["/admin"],
            "record_sessions": true
        }));
        assert_eq!(
            shown,
            json!({ "exclude": ["/admin"], "record_sessions": true })
        );
        assert_eq!(public_settings(&Value::Null), json!({}));
    }

    #[test]
    fn every_tool_requires_a_site_and_declares_its_output() {
        for tool in tools() {
            assert_eq!(
                tool["inputSchema"]["required"][0], "site",
                "{}",
                tool["name"]
            );
            assert_eq!(tool["outputSchema"]["type"], "object", "{}", tool["name"]);
        }
    }
}
