//! MCP server analytics of this endpoint itself.
//!
//! Micaforge measures the MCP servers its users run (`@micaforge/sdk-server`,
//! `mcp_calls`, the "MCP servers" screen). This module measures its own:
//! every `tools/call`, `prompts/get` and `resources/read` answered on
//! `/api/mcp` becomes one `mcp_calls` row for the site named by
//! `MICAFORGE_MCP_SELF_SITE`, and with that variable unset nothing is
//! recorded.
//!
//! The row carries what the SDK's row carries, by the same rules: the client's
//! name and version from `initialize`, the negotiated revision, the transport
//! (`streamable-http`), a keyed digest of the session, the handler time, how
//! the call ended (`ok`, `error` with its class and JSON-RPC code, or
//! `tool_error` for an `isError` result) and the argument and result sizes.
//! Never an argument value, a result, or an error message. It is cleaned by
//! the intake's own [`row_of`], so a row written here and a row sent over
//! `POST /api/log/mcp` cannot differ in what they keep.
//!
//! Writing is a push onto the `mcp_calls` writer lane, which returns at once
//! and never fails the caller: the measurement can lose a row, never a call.

use std::time::Instant;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;

use super::mcp_session::Caller;
use super::model_context::{row_of, WireCall};
use crate::state::AppState;

/// The methods measured: the same three the SDK measures.
const MEASURED: [&str; 3] = ["tools/call", "prompts/get", "resources/read"];

/// The server's name, in `serverInfo` and on every row.
pub(crate) const SERVER_NAME: &str = "micaforge";

/// The transport label of this endpoint.
const TRANSPORT: &str = "streamable-http";

/// When and on which clock a measured call began.
pub(crate) struct Started {
    at: DateTime<Utc>,
    clock: Instant,
}

/// Start measuring `method`, or `None` for a method that is not measured.
pub(crate) fn start(method: &str) -> Option<Started> {
    MEASURED.contains(&method).then(|| Started {
        at: Utc::now(),
        clock: Instant::now(),
    })
}

/// How a measured call ended.
pub(crate) enum Ended<'a> {
    /// A result.
    Answered(&'a Value),
    /// An `isError` tool result, with the Micaforge error code behind it.
    ToolError(&'a Value, &'a str),
    /// A JSON-RPC error: its numeric code and its class.
    Failed { code: i64, class: &'a str },
}

/// Record one measured call for the configured site. Does nothing when no
/// site is configured.
pub(crate) fn record(
    st: &AppState,
    caller: Option<&Caller>,
    method: &str,
    params: &Value,
    started: Started,
    ended: Ended<'_>,
) {
    let Some(site) = st.cfg.mcp_self_site else {
        return;
    };
    let call = wire_call(caller, method, params, &started, &ended);
    if let Some(row) = row_of(site, call, Utc::now()) {
        st.mcp_calls.push(row);
    }
}

/// The wire form of one measured call, before the intake's cleaning.
fn wire_call(
    caller: Option<&Caller>,
    method: &str,
    params: &Value,
    started: &Started,
    ended: &Ended<'_>,
) -> WireCall {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let name = if method == "resources/read" {
        text("uri")
    } else {
        text("name")
    };
    // Sizes are of the JSON text, as the SDK measures them. A resource read
    // has no arguments, only its URI.
    let arg_bytes = match params.get("arguments") {
        Some(args) if method != "resources/read" => size_of(args),
        _ => 0,
    };
    let (status, error_type, error_code, result_bytes) = match ended {
        Ended::Answered(result) => ("ok", String::new(), None, size_of(result)),
        Ended::ToolError(result, code) => {
            ("tool_error", (*code).to_string(), None, size_of(result))
        }
        Ended::Failed { code, class } => ("error", (*class).to_string(), Some(*code), 0),
    };
    let client = caller.and_then(|c| c.client.as_ref());
    WireCall {
        timestamp: started.at.to_rfc3339_opts(SecondsFormat::Millis, true),
        server_name: SERVER_NAME.to_string(),
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        method: method.to_string(),
        name: name.to_string(),
        client_name: client.map(|c| c.name.clone()).unwrap_or_default(),
        client_version: client.and_then(|c| c.version.clone()).unwrap_or_default(),
        protocol_version: caller
            .and_then(Caller::protocol)
            .unwrap_or_default()
            .to_string(),
        transport: TRANSPORT.to_string(),
        session_hash: caller.map(|c| c.session_hash.clone()).unwrap_or_default(),
        duration_ms: Some(started.clock.elapsed().as_secs_f64() * 1000.0),
        status: status.to_string(),
        error_type,
        error_code,
        arg_bytes: Some(arg_bytes as f64),
        result_bytes: Some(result_bytes as f64),
        arguments: None,
        sdk_version: format!("server/{}", env!("CARGO_PKG_VERSION")),
    }
}

/// Bytes of a value's JSON text.
fn size_of(value: &Value) -> usize {
    value.to_string().len()
}

#[cfg(test)]
mod tests {
    use super::super::mcp_session::ClientFacts;
    use super::*;
    use serde_json::json;

    fn caller() -> Caller {
        Caller {
            client: Some(ClientFacts {
                name: "Claude Code".into(),
                version: Some("2.1".into()),
                protocol: Some("2025-11-25".into()),
                holder: None,
            }),
            session_hash: "0123456789abcdef0123456789abcdef".into(),
            protocol_header: None,
        }
    }

    #[test]
    fn only_the_three_call_methods_are_measured() {
        assert!(start("tools/call").is_some());
        assert!(start("prompts/get").is_some());
        assert!(start("resources/read").is_some());
        assert!(start("tools/list").is_none());
        assert!(start("initialize").is_none());
    }

    #[test]
    fn a_tool_call_keeps_sizes_and_never_values() {
        let params = json!({ "name": "run_report", "arguments": { "site": 1, "q": "secret" } });
        let result = json!({ "content": [{ "type": "text", "text": "{}" }] });
        let started = start("tools/call").unwrap();
        let caller = caller();
        let call = wire_call(
            Some(&caller),
            "tools/call",
            &params,
            &started,
            &Ended::Answered(&result),
        );
        assert_eq!(call.name, "run_report");
        assert_eq!(call.status, "ok");
        assert_eq!(
            call.arg_bytes,
            Some(params["arguments"].to_string().len() as f64)
        );
        assert_eq!(call.result_bytes, Some(result.to_string().len() as f64));
        assert_eq!(call.client_name, "Claude Code");
        assert_eq!(call.client_version, "2.1");
        assert_eq!(call.protocol_version, "2025-11-25");
        assert_eq!(call.transport, "streamable-http");
        assert!(call.arguments.is_none());

        let row = row_of(9, call, Utc::now()).expect("a measured call is a row");
        assert_eq!(row.site_id, 9);
        assert_eq!(row.session_hash, "0123456789abcdef0123456789abcdef");
        assert!(row.arguments.is_empty());
    }

    #[test]
    fn failures_carry_their_class_and_code_but_no_message() {
        let params = json!({ "name": "nope" });
        let started = start("tools/call").unwrap();
        let failed = wire_call(
            None,
            "tools/call",
            &params,
            &started,
            &Ended::Failed {
                code: -32602,
                class: "unknown_tool",
            },
        );
        assert_eq!(failed.status, "error");
        assert_eq!(failed.error_type, "unknown_tool");
        assert_eq!(failed.error_code, Some(-32602));
        assert_eq!(failed.result_bytes, Some(0.0));
        assert_eq!(failed.client_name, "");

        let result = json!({ "isError": true });
        let tool = wire_call(
            None,
            "tools/call",
            &params,
            &start("tools/call").unwrap(),
            &Ended::ToolError(&result, "validation_error"),
        );
        assert_eq!(tool.status, "tool_error");
        assert_eq!(tool.error_type, "validation_error");
        assert_eq!(tool.error_code, None);
    }

    #[test]
    fn a_resource_is_named_by_its_uri_without_a_query() {
        let params = json!({ "uri": "micaforge://reference/query?x=1" });
        let result = json!({ "contents": [] });
        let call = wire_call(
            None,
            "resources/read",
            &params,
            &start("resources/read").unwrap(),
            &Ended::Answered(&result),
        );
        assert_eq!(call.arg_bytes, Some(0.0));
        let row = row_of(1, call, Utc::now()).unwrap();
        assert_eq!(row.name, "micaforge://reference/query");
    }
}
