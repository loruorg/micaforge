//! MCP resources: `resources/list`, `resources/templates/list` and
//! `resources/read`.
//!
//! One document: the query language every report tool takes (windows,
//! audiences, dimensions, metrics per audience, filter operators), so a client
//! can attach it to a conversation once instead of the model rediscovering it
//! through failed calls. It is built from the same constants the tools check
//! against, so it cannot drift from them. Site data is never a resource: it
//! is read through the tools, which check the caller's access.

use micaforge_core::Audience;
use micaforge_query::stats::report_metrics;
use serde_json::{json, Value};

use super::mcp::DIMENSION_NAMES;

/// The one resource's address.
const QUERY_LANGUAGE: &str = "micaforge://reference/query-language";

/// `resources/list`.
pub(crate) fn list() -> Value {
    json!({ "resources": [{
        "uri": QUERY_LANGUAGE,
        "name": "query-language",
        "title": "Micaforge query language",
        "description": "Windows, audiences, dimensions, metrics per audience and filter \
    operators that every report tool takes.",
        "mimeType": "text/markdown",
    }]})
}

/// `resources/templates/list`: none.
pub(crate) fn templates() -> Value {
    json!({ "resourceTemplates": [] })
}

/// `resources/read`. The error is the sentence for a JSON-RPC `-32002`
/// (resource not found) or `-32602`.
pub(crate) fn read(params: &Value) -> Result<Value, (i64, String)> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or((-32602, "`resources/read` needs a `uri`".to_string()))?;
    if uri != QUERY_LANGUAGE {
        return Err((
            -32002,
            format!("no resource `{uri}`; call `resources/list`"),
        ));
    }
    Ok(json!({ "contents": [{
        "uri": QUERY_LANGUAGE,
        "mimeType": "text/markdown",
        "text": query_language(),
    }]}))
}

/// The document.
fn query_language() -> String {
    let metrics = |audience: Audience| {
        report_metrics(audience)
            .iter()
            .map(|m| format!("`{}`", m.as_str()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "# Micaforge query language\n\n\
## Window\n\
`range`: today, yesterday, 24h, 7d, 30d, 90d, 12mo, mtd, ytd, all, or `<n>h`, `<n>d`, \
`<n>mo`. Or `start` and `end` as ISO-8601; a bare date is the site's own midnight. `tz` \
overrides the site's timezone. `compare`: none, previous, year.\n\n\
## Audience\n\
`human` (people in browsers, the default), `agent` (named crawlers and AI fetchers), `all`. \
A call without it reports people only.\n\n\
## Dimensions\n\
{DIMENSION_NAMES}. Agents record only hostname, pathname, querystring, country, asn_org, \
agent_id, operator, purpose, verified, robots_allowed, status, content_type and format \
(html, markdown, llms_txt, robots_txt, sitemap, feed, json, other: what was fetched). \
`get_site_schema` lists the event names, `props.<key>` keys, flag keys and UTM values a site \
has.\n\n\
## Metrics for `run_report`\n\
- human: {human}\n\
- agent: {agent}\n\
- all: {all}\n\n\
`conversions` and `conversion_rate` need a `goal`. The Citation Gap ratio is \
`get_citation_gap`.\n\n\
## Filters\n\
An array of `{{\"dimension\", \"op\", \"value\"}}`, all of which hold, or \
`{{\"logic\": \"or\", \"filters\": [...]}}`. Operators: is, is_not (a list value means any \
of), contains, not_contains, starts_with, ends_with, matches (RE2), gt, lt, gte, lte, is_set, \
is_not_set.\n\n\
## Conditions on metrics\n\
`having` in `run_report`: `{{\"metric\", \"op\", \"value\"}}` with op gt, gte, lt, lte, eq, ne, \
on a metric the report requests.\n",
        human = metrics(Audience::Human),
        agent = metrics(Audience::Agent),
        all = metrics(Audience::All),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_is_listed_and_readable() {
        let listed = list();
        let uri = listed["resources"][0]["uri"].as_str().unwrap();
        let doc = read(&json!({ "uri": uri })).unwrap();
        let text = doc["contents"][0]["text"].as_str().unwrap();
        assert!(text.contains("agent_fetches") && text.contains("props.<key>"));
        assert_eq!(
            read(&json!({ "uri": "micaforge://nope" })).unwrap_err().0,
            -32002
        );
        assert_eq!(read(&json!({})).unwrap_err().0, -32602);
    }
}
