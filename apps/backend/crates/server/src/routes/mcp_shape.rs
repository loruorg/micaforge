//! The MCP shapes around a tool: its descriptor's `title` and `annotations`,
//! and its result's `structuredContent` and `isError`.
//!
//! ## Descriptors
//!
//! Every tool carries a `title` and all four behaviour hints. A module may set
//! them; what it leaves out is filled here by one rule: a tool that declares
//! no `annotations` is a read (`readOnlyHint: true`), and a write must say it
//! is one. A test in [`super::mcp`] holds every write to that.
//!
//! ## Results
//!
//! A tool answers JSON. The result carries it twice, as the specification
//! asks: as `structuredContent` (an object; a list is wrapped as `items`) and
//! as its compact JSON text, for a client that reads only `content`.
//!
//! A failure the model can fix (an unknown dimension, a malformed filter, a
//! site it cannot read, a missing scope) is a tool result with `isError: true`
//! and a sentence that says how to fix the call, because the model reads a
//! tool result and a client often hides a protocol error from it. A failure
//! of the server itself stays a JSON-RPC error (see [`super::mcp`]).

use micaforge_core::Error;
use serde_json::{json, Map, Value};

/// Give a tool descriptor its `title` and complete `annotations`.
pub(crate) fn finish_tool(mut tool: Value) -> Value {
    let Some(object) = tool.as_object_mut() else {
        return tool;
    };
    if !object.contains_key("title") {
        let name = object.get("name").and_then(Value::as_str).unwrap_or("");
        object.insert("title".into(), Value::String(title_of(name)));
    }
    let mut hints = object
        .get("annotations")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let read_only = hints
        .get("readOnlyHint")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    hints
        .entry("readOnlyHint")
        .or_insert(Value::Bool(read_only));
    // The specification's own defaults for a write are the cautious ones.
    hints
        .entry("destructiveHint")
        .or_insert(Value::Bool(!read_only));
    hints
        .entry("idempotentHint")
        .or_insert(Value::Bool(read_only));
    hints.entry("openWorldHint").or_insert(Value::Bool(false));
    object.insert("annotations".into(), Value::Object(hints));
    tool
}

/// A readable title from a tool's name: `get_citation_gap` is
/// `Citation gap`, `list_mcp_calls` is `List MCP calls`.
fn title_of(name: &str) -> String {
    let words: Vec<String> = name
        .strip_prefix("get_")
        .unwrap_or(name)
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| match w {
            "mcp" => "MCP".to_string(),
            "github" => "GitHub".to_string(),
            "ai" => "AI".to_string(),
            "utm" => "UTM".to_string(),
            other => other.to_string(),
        })
        .collect();
    let mut title = words.join(" ");
    if let Some(first) = title.get(0..1) {
        title = format!("{}{}", first.to_uppercase(), &title[1..]);
    }
    title
}

/// Refuse an argument the tool does not take.
///
/// Every schema says `additionalProperties: false`, and few clients check it. A
/// model that sends `top_k` for `limit` would otherwise get the answer to
/// another question.
pub(crate) fn only_known(tool: &Value, args: &Value) -> Result<(), Error> {
    let (Some(args), Some(known)) = (
        args.as_object(),
        tool["inputSchema"]["properties"].as_object(),
    ) else {
        return Ok(());
    };
    let Some(unknown) = args.keys().find(|k| !known.contains_key(*k)) else {
        return Ok(());
    };
    let takes = if known.is_empty() {
        "it takes none".to_string()
    } else {
        let names: Vec<&str> = known.keys().map(String::as_str).collect();
        format!("it takes {}", names.join(", "))
    };
    Err(Error::validation(
        unknown.as_str(),
        format!("is not an argument of this tool; {takes}"),
    ))
}

/// A successful tool result.
pub(crate) fn success(payload: Value) -> Value {
    // Compact rather than pretty: the reader is a context window, and
    // indentation is tokens spent on whitespace.
    let text = payload.to_string();
    let structured = match payload {
        Value::Object(map) => Value::Object(map),
        Value::Array(items) => json!({ "items": items }),
        other => json!({ "value": other }),
    };
    json!({
        "content": [ { "type": "text", "text": text } ],
        "structuredContent": structured,
        "isError": false
    })
}

/// The `isError` result for a failure the model can fix, or `None` for one it
/// cannot, which the caller answers as a JSON-RPC error.
pub(crate) fn tool_error(e: &Error) -> Option<Value> {
    let fixable = matches!(
        e,
        Error::Validation { .. }
            | Error::BadRequest(_)
            | Error::NotFound(_)
            | Error::Forbidden(_)
            | Error::Conflict(_)
            | Error::RateLimited { .. }
    );
    if !fixable || !e.is_public() {
        return None;
    }
    let mut sentence = e.to_string();
    if !sentence.ends_with('.') {
        sentence.push('.');
    }
    let text = format!(
        "{sentence} {hint} (error code: {code})",
        hint = hint(e),
        code = e.code()
    );
    // The code and field travel in `_meta` for a program to branch on, not in
    // `structuredContent`: a client checks that against the tool's
    // `outputSchema`, and an error is not the tool's answer.
    let mut detail = Map::new();
    detail.insert("code".into(), Value::String(e.code().to_string()));
    if let Some(field) = e.field() {
        detail.insert("field".into(), Value::String(field.to_string()));
    }
    Some(json!({
        "content": [ { "type": "text", "text": text } ],
        "isError": true,
        "_meta": { ERROR_META: detail }
    }))
}

/// The `_meta` key of an `isError` result's code and field.
pub(crate) const ERROR_META: &str = "micaforge.com/error";

/// How to fix the call, by what failed.
fn hint(e: &Error) -> String {
    match e {
        Error::NotFound(what) if what.starts_with("site") => {
            "Call `list_sites` for the site ids this credential can read.".into()
        }
        Error::NotFound(_) => {
            "Check the id against the matching list tool, then call again.".into()
        }
        Error::Forbidden(_) => {
            "This credential lacks the right for this call. Tell the person which scope or role it needs; do not retry.".into()
        }
        Error::RateLimited { .. } => "Wait, then call again.".into(),
        Error::Conflict(_) => {
            "Read the current state with the matching list tool, then call again.".into()
        }
        _ => match e.field().unwrap_or_default() {
            "site" => "Call `list_sites` for the numeric site ids.".into(),
            "dimension" | "dimensions" | "breakdown" => {
                "Use a dimension name from this tool's input schema, or `props.<key>` and `flag.<key>` with a key `get_site_schema` lists.".into()
            }
            "metric" | "metrics" => {
                "Use a metric the message lists for this audience.".into()
            }
            "having" => {
                "Each `having` entry is {\"metric\", \"op\", \"value\"}, with a metric the report requests and op one of gt, gte, lt, lte, eq, ne.".into()
            }
            "order_by" => {
                "Order by a requested metric or dimension: {\"field\": \"visitors\", \"desc\": true}.".into()
            }
            "filters" => {
                "Filters are an array of {\"dimension\", \"op\", \"value\"}; see this tool's `filters` schema, and `get_site_schema` for the keys and values a site has.".into()
            }
            "range" | "start" | "end" | "tz" | "compare" | "granularity" => {
                "Use a named range such as `7d` or `30d`, or ISO-8601 `start` and `end`.".into()
            }
            field if field.starts_with("steps") => {
                "Give each step a `path` (a `*` matches any text), an `event`, or `filters`; a funnel takes 2 to 12 steps.".into()
            }
            "" => "Fix the arguments and call again.".into(),
            field => format!("Fix the `{field}` argument and call again."),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_without_hints_is_a_read_and_gets_a_title() {
        let tool = finish_tool(json!({ "name": "get_citation_gap", "description": "x" }));
        assert_eq!(tool["title"], "Citation gap");
        assert_eq!(
            tool["annotations"],
            json!({ "readOnlyHint": true, "destructiveHint": false,
                    "idempotentHint": true, "openWorldHint": false })
        );
        assert_eq!(title_of("list_mcp_calls"), "List MCP calls");
        assert_eq!(
            title_of("create_github_issue_from_feedback"),
            "Create GitHub issue from feedback"
        );
    }

    #[test]
    fn a_declared_write_keeps_its_hints_and_gains_the_cautious_rest() {
        let tool = finish_tool(json!({ "name": "delete_flag", "title": "Delete a flag",
            "annotations": { "readOnlyHint": false, "idempotentHint": true } }));
        assert_eq!(tool["title"], "Delete a flag");
        assert_eq!(tool["annotations"]["readOnlyHint"], false);
        assert_eq!(tool["annotations"]["destructiveHint"], true);
        assert_eq!(tool["annotations"]["idempotentHint"], true);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
    }

    #[test]
    fn a_misspelt_argument_is_named_with_the_ones_the_tool_takes() {
        let tool = json!({ "name": "get_pages",
            "inputSchema": { "properties": { "site": {}, "limit": {} } } });
        assert!(only_known(&tool, &json!({ "site": 1, "limit": 5 })).is_ok());
        let e = only_known(&tool, &json!({ "site": 1, "top_k": 5 })).unwrap_err();
        assert_eq!(e.field(), Some("top_k"));
        let text = e.to_string();
        assert!(text.contains("site") && text.contains("limit"), "{text}");

        let none = json!({ "name": "list_sites", "inputSchema": { "properties": {} } });
        let e = only_known(&none, &json!({ "site": 1 })).unwrap_err();
        assert!(e.to_string().contains("takes none"), "{e}");
    }

    #[test]
    fn a_result_carries_its_json_twice() {
        let out = success(json!({ "rows": [1] }));
        assert_eq!(out["structuredContent"], json!({ "rows": [1] }));
        assert_eq!(out["content"][0]["text"], "{\"rows\":[1]}");
        assert_eq!(out["isError"], false);
        let list = success(json!([1, 2]));
        assert_eq!(list["structuredContent"], json!({ "items": [1, 2] }));
        assert_eq!(list["content"][0]["text"], "[1,2]");
    }

    #[test]
    fn a_fixable_failure_is_a_tool_result_that_says_how_to_fix_it() {
        let bad = tool_error(&Error::validation("dimension", "unknown dimension `pagez`")).unwrap();
        assert_eq!(bad["isError"], true);
        let text = bad["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("pagez") && text.contains("get_site_schema"),
            "{text}"
        );
        assert!(text.contains("validation_error"));
        assert_eq!(bad["_meta"][ERROR_META]["code"], "validation_error");
        assert_eq!(bad["_meta"][ERROR_META]["field"], "dimension");
        assert!(bad.get("structuredContent").is_none());

        let site = tool_error(&Error::not_found("site 9")).unwrap();
        assert!(site["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("list_sites"));

        // The server's own failures are not the model's to fix.
        assert!(tool_error(&Error::Database("SELECT".into())).is_none());
        assert!(tool_error(&Error::Internal("x".into())).is_none());
        assert!(tool_error(&Error::Unauthorized("x".into())).is_none());
    }
}
