//! `POST /api/mcp` — a Model Context Protocol server over the product.
//!
//! `PRODUCT.md` lists, among the differentiating surface, "an MCP server so an
//! agent can query the analytics it is helping to produce". That sentence is the
//! whole design brief. The agents this product counts on one screen can, through
//! this endpoint, read the count. The read tools are the HTTP reads already in
//! `docs/CONTRACT.md` §3.3, answered by the same query functions over the same
//! query envelope; the few write tools (goals, annotations, feedback) and the
//! `ask` tool call the same functions their HTTP routes call.
//!
//! ## The shape
//!
//! JSON-RPC 2.0 over a single HTTP POST (the Streamable HTTP transport without
//! server-sent streams). The protocol revision is negotiated in `initialize`
//! from [`SUPPORTED_VERSIONS`], and a later request whose
//! `MCP-Protocol-Version` header names a revision this server does not speak
//! is refused with `400`. The 2026-07-28 revision, which has no `initialize`,
//! is answered beside them ([`super::mcp_modern`]). The methods: `initialize`,
//! `server/discover`, `ping`, `tools/list`,
//! `tools/call`, `prompts/list`, `prompts/get` ([`super::mcp_prompts`]),
//! `resources/list`, `resources/templates/list` and `resources/read`
//! ([`super::mcp_resources`]). Batches are accepted, and a notification (a
//! member with no `id`) is answered with no response, which is what JSON-RPC
//! requires. `tools/call` is a request in MCP and never a notification, so a
//! call sent without an `id` is not performed.
//!
//! `initialize` answers with an `Mcp-Session-Id` header, and
//! `DELETE /api/mcp` with that header ends the session. What a session holds
//! and who reads it is in [`super::mcp_session`]. Every `tools/call`,
//! `prompts/get` and `resources/read` is measured into `mcp_calls` when the
//! install names a site for it ([`super::mcp_meter`]).
//!
//! ## Tools
//!
//! Every tool has a `title` and the four behaviour hints, and a result carries
//! its JSON as `structuredContent` beside the text ([`super::mcp_shape`]).
//! Tools whose answer has a fixed shape declare an `outputSchema`.
//!
//! ## Adding tools
//!
//! Tools for another area live in their own file, `routes/mcp_<area>.rs`,
//! exposing `pub fn tools() -> Vec<Value>` and
//! `pub async fn call(st, auth, name, args) -> Option<Result<Value>>` (`None`
//! for a name it does not own). Registering it is one line in
//! [`extension_tools`] and one in [`call_extension`].
//!
//! ## Errors: tool results for the model, JSON-RPC objects for the rest
//!
//! A failure the model can fix by changing its call (a bad dimension, a
//! malformed filter, a site it cannot read, a missing scope) is a tool result
//! with `isError: true` and a sentence that says how to fix it, because the
//! model reads tool results and clients often hide protocol errors from it.
//! Every other failure after parsing (an unknown tool or method, a store that
//! would not answer) comes back as `{"jsonrpc":"2.0","id":…,"error":{…}}` with
//! HTTP 200. An MCP client that receives a naked 4xx has to guess which of its
//! batched calls failed and generally just reports "the server is broken". The
//! exceptions are authentication, which is a property of the transport rather
//! than of any request in it and is answered with the ordinary `401` envelope,
//! and an unsupported `MCP-Protocol-Version` header, which the specification
//! answers with `400`.
//!
//! Error text is filtered the same way the HTTP layer filters it: driver and
//! upstream messages carry query fragments and host names, so
//! [`micaforge_core::Error::is_public`] decides whether the sentence travels or
//! whether a fixed one does. The stable `snake_case` code always travels, in
//! `error.data.code`, because that is what a caller can branch on.
//!
//! ## A key or an OAuth token, never a session
//!
//! The caller here is a program. A session cookie belongs to a browser, and an
//! agent that has one is an agent running inside somebody's dashboard tab. The
//! endpoint therefore takes one of two credentials a person issued on purpose:
//! an API key (`Bearer mfg_…`), or an OAuth access token (`Bearer mfo_…`) from
//! the flow in [`super::oauth`], which a client obtains by itself and a person
//! approves in the dashboard. Without either, the `401` carries a
//! `WWW-Authenticate` header naming the protected resource metadata, which is
//! how an MCP client discovers that flow.
//!
//! A request with no `Authorization` header at all may still connect and list
//! the tools, prompts and resources ([`OPEN_METHODS`]), which is what MCP
//! directories check. The three are fixed catalogues, the same for every
//! credential, so each list is the full one.
//! Everything else without a credential gets the `401`, and the session such
//! a client opens belongs to the first credential that uses it
//! ([`super::mcp_session`]).
//!
//! ## What the credential can reach
//!
//! Its own grant ([`crate::extract::KeyGrant`]) and nothing more: `stats:read`
//! to reach the endpoint at all, the sites of its own organisation, only its
//! own site when a key was minted for one, and `manage:write` for the write
//! tools. A key resolves against the organisation's owner, and an OAuth token
//! against the person who approved it; neither carries more than its grant.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use chrono_tz::Tz;
use micaforge_core::{
    filters, time, Audience, Compare, Dimension, Error, Granularity, Metric, QueryEnvelope,
};
use micaforge_query::{agents_q, gap, stats};
use micaforge_store::models::sites::{self, Site};
use serde_json::{json, Map, Value};
use std::sync::OnceLock;
use uuid::Uuid;

use super::agents::{agent_envelope, json_body};
use super::{mcp_meter, mcp_modern, mcp_prompts, mcp_resources, mcp_session, mcp_shape};
use crate::error::ApiError;
use crate::extract::{AuthMethod, AuthUser, KeyGrant};
use crate::state::AppState;

/// The protocol revisions with an `initialize` that this server speaks, newest
/// first.
pub const SUPPORTED_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// What a client may send without a credential: enough to connect and list
/// what `initialize` advertises.
const OPEN_METHODS: [&str; 8] = [
    "initialize",
    "server/discover",
    "notifications/initialized",
    "ping",
    "tools/list",
    "prompts/list",
    "resources/list",
    "resources/templates/list",
];

/// The methods, for the answer to one that does not exist.
const METHODS: &str = "initialize, server/discover, ping, tools/list, tools/call, prompts/list, \
prompts/get, resources/list, resources/templates/list and resources/read";

/// The product's site and logo, for `serverInfo`.
const WEBSITE_URL: &str = "https://micaforge.com";
const ICON_URL: &str = "https://micaforge.com/mark.svg";

pub use super::mcp_session::{client_name, via};

/// The revision to answer a client that asked for `asked`: its own when this
/// server speaks it, otherwise the newest this server does; the client decides
/// whether it can work with that.
pub(crate) fn negotiate(asked: Option<&str>) -> &'static str {
    asked
        .and_then(|v| SUPPORTED_VERSIONS.iter().find(|s| **s == v))
        .copied()
        .unwrap_or(SUPPORTED_VERSIONS[0])
}

/// The tools of the other areas, appended after this module's own.
///
/// One line per area module. See "Adding tools" in the module notes.
fn extension_tools() -> Vec<Value> {
    let mut tools = Vec::new();
    tools.extend(super::mcp_ai::tools());
    tools.extend(super::mcp_feedback::tools());
    tools.extend(super::mcp_annotations::tools());
    tools.extend(super::mcp_goals::tools());
    // Site-scoped reads: dispatched from `run_tool` after the site is
    // authorised, rather than from `call_extension`.
    tools.extend(super::mcp_monitoring::tools());
    tools.extend(super::mcp_flags::tools());
    tools.extend(super::mcp_links::tools());
    tools.extend(super::mcp_search::tools());
    tools.extend(super::mcp_github::tools());
    tools.extend(super::mcp_servers::tools());
    tools.extend(super::mcp_report::tools());
    tools.extend(super::mcp_funnel::tools());
    tools.extend(super::mcp_realtime::tools());
    tools.extend(super::mcp_site::tools());
    tools.extend(super::mcp_behaviour::tools());
    tools
}

/// Offer a call to each area module in turn; `None` when none owns the name.
///
/// One line per area module. See "Adding tools" in the module notes.
async fn call_extension(
    st: &AppState,
    auth: &AuthUser,
    name: &str,
    args: &Value,
) -> Option<micaforge_core::Result<Value>> {
    if let Some(done) = super::mcp_ai::call(st, auth, name, args).await {
        return Some(done);
    }
    if let Some(done) = super::mcp_feedback::call(st, auth, name, args).await {
        return Some(done);
    }
    if let Some(done) = super::mcp_annotations::call(st, auth, name, args).await {
        return Some(done);
    }
    if let Some(done) = super::mcp_goals::call(st, auth, name, args).await {
        return Some(done);
    }
    if let Some(done) = super::mcp_flags::call(st, auth, name, args).await {
        return Some(done);
    }
    if let Some(done) = super::mcp_links::call(st, auth, name, args).await {
        return Some(done);
    }
    if let Some(done) = super::mcp_github::call(st, auth, name, args).await {
        return Some(done);
    }
    None
}

/// Most rows one tool call will return.
///
/// Lower than the HTTP ceiling of ten thousand on purpose. The consumer here is
/// a context window, and ten thousand breakdown rows is not an answer to any
/// question an agent can usefully ask — it is a way to spend a budget. A caller
/// that genuinely needs the whole table uses the CSV export, which streams.
const MAX_TOOL_ROWS: u32 = 1_000;

/// The MCP endpoint.
///
/// Absolute path, merged at the root. See the note on [`super::agents::router`].
pub fn router() -> Router<AppState> {
    Router::new().route("/api/mcp", post(handle).delete(end_session))
}

// ---------------------------------------------------------------------------
// JSON-RPC vocabulary
// ---------------------------------------------------------------------------

/// The body was not JSON at all.
pub(crate) const PARSE_ERROR: i64 = -32700;
/// Well-formed JSON that is not a JSON-RPC request.
pub(crate) const INVALID_REQUEST: i64 = -32600;
/// A method this server does not implement.
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;
/// The method exists; the arguments do not work.
pub(crate) const INVALID_PARAMS: i64 = -32602;
/// Ours, not the caller's.
const INTERNAL_ERROR: i64 = -32603;
/// `resources/read` of a URI this server does not have, as MCP numbers it.
const RESOURCE_NOT_FOUND: i64 = -32002;

// The `-32000..-32099` block is reserved for server-defined errors. These mirror
// the HTTP statuses the same failures get on the REST surface, so a client that
// uses both sees one taxonomy rather than two.

/// No usable credential.
const ERR_UNAUTHORIZED: i64 = -32001;
/// A valid credential without the rights for this call.
const ERR_FORBIDDEN: i64 = -32002;
/// The site, goal or record does not exist, or the caller may not know it does.
const ERR_NOT_FOUND: i64 = -32003;
/// Too many calls.
const ERR_RATE_LIMITED: i64 = -32004;
/// The call collides with existing state.
const ERR_CONFLICT: i64 = -32005;
/// A dependency outside the process failed.
const ERR_UPSTREAM: i64 = -32006;

/// A JSON-RPC error object, before it is placed in a response.
#[derive(Debug, Clone)]
pub(crate) struct RpcError {
    /// The numeric code a client branches on.
    pub(crate) code: i64,
    /// One human sentence. Never carries store or driver text.
    pub(crate) message: String,
    /// The Micaforge error code, and the offending field when there is one.
    pub(crate) data: Option<Value>,
}

impl RpcError {
    /// A protocol-level failure, which has no Micaforge error behind it.
    pub(crate) fn protocol(code: i64, message: impl Into<String>) -> RpcError {
        RpcError {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// The failure's class for the measurement: the Micaforge code when one
    /// is behind it, the JSON-RPC name of the code otherwise. Never the message.
    fn class(&self) -> String {
        if let Some(code) = self
            .data
            .as_ref()
            .and_then(|d| d.get("code"))
            .and_then(Value::as_str)
        {
            return code.to_string();
        }
        match self.code {
            PARSE_ERROR => "parse_error",
            INVALID_REQUEST => "invalid_request",
            METHOD_NOT_FOUND => "method_not_found",
            INVALID_PARAMS => "invalid_params",
            RESOURCE_NOT_FOUND => "resource_not_found",
            _ => "internal_error",
        }
        .to_string()
    }
}

/// Translate a Micaforge failure into a JSON-RPC error.
///
/// `tool` names the call in the log line, which is the only place the real
/// message of a store failure is written. The response gets a fixed sentence:
/// ClickHouse error text quotes the failing statement, and a bound filter value
/// is inside that statement.
pub(crate) fn rpc_error_from(tool: &str, e: Error) -> RpcError {
    let code = match &e {
        Error::NotFound(_) => ERR_NOT_FOUND,
        Error::Unauthorized(_) => ERR_UNAUTHORIZED,
        Error::Forbidden(_) => ERR_FORBIDDEN,
        Error::Conflict(_) => ERR_CONFLICT,
        Error::Validation { .. } | Error::BadRequest(_) => INVALID_PARAMS,
        Error::RateLimited { .. } => ERR_RATE_LIMITED,
        Error::Upstream(_) => ERR_UPSTREAM,
        Error::Database(_) | Error::Internal(_) => INTERNAL_ERROR,
    };

    let mut data = Map::new();
    data.insert("code".to_string(), Value::String(e.code().to_string()));
    if let Some(field) = e.field() {
        data.insert("field".to_string(), Value::String(field.to_string()));
    }
    data.insert("tool".to_string(), Value::String(tool.to_string()));

    let message = if e.is_public() {
        e.to_string()
    } else {
        tracing::error!(tool, error = %e, "mcp tool call failed");
        "the analytics store could not answer this call".to_string()
    };

    RpcError {
        code,
        message,
        data: Some(Value::Object(data)),
    }
}

/// A successful JSON-RPC response.
pub(crate) fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// A failed JSON-RPC response.
///
/// `data` is omitted rather than sent as `null` when there is nothing to put in
/// it, because a client that tests for the key's presence should not have to
/// also test for its nullity.
pub(crate) fn rpc_fail(id: Value, error: &RpcError) -> Value {
    let mut object = Map::new();
    object.insert("code".to_string(), json!(error.code));
    object.insert("message".to_string(), Value::String(error.message.clone()));
    if let Some(data) = &error.data {
        object.insert("data".to_string(), data.clone());
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": Value::Object(object) })
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

/// The single MCP entry point.
///
/// The body is taken as bytes and parsed here rather than through
/// `Json<Value>`, so that a malformed body becomes a JSON-RPC `-32700` instead
/// of the framework's own `400`. A client that spoke JSON-RPC to us deserves to
/// be told what was wrong in the dialect it was speaking.
async fn handle(
    State(st): State<AppState>,
    auth: std::result::Result<AuthUser, ApiError>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    // No credential at all may connect and list the tools; a credential that
    // does not work, and anything else without one, gets the challenge.
    let auth = match program(&st, auth, &headers)? {
        Ok(auth) => Some(auth),
        Err(_) if !headers.contains_key(header::AUTHORIZATION) => None,
        Err(challenge) => return Ok(challenge),
    };
    let payload = serde_json::from_slice::<Value>(&body).ok();
    if auth.is_none() && !payload.as_ref().is_some_and(open_to_anyone) {
        return Ok(challenge(&st));
    }

    let Some(payload) = payload else {
        let err = RpcError::protocol(PARSE_ERROR, "the request body is not valid JSON");
        return Ok(json_response(rpc_fail(Value::Null, &err)));
    };

    // Which rules the request is written for. One in a revision this server
    // does not speak, or whose headers and body disagree, is refused rather
    // than answered in a dialect the client cannot read.
    let protocol_header = header_text(&headers, "mcp-protocol-version");
    match mcp_modern::speaks(&headers, &payload) {
        Ok(true) => return Ok(answer_modern(&st, auth.as_ref(), &payload, protocol_header).await),
        Ok(false) => {}
        Err(error) => {
            let id = payload.get("id").cloned().unwrap_or(Value::Null);
            let refused = Json(rpc_fail(id, &error));
            return Ok((StatusCode::BAD_REQUEST, refused).into_response());
        }
    }

    // A session the client was given by `initialize`, and what it registered
    // there. Unknown or absent is no session, not an error; a session of a
    // credential, named by a request without one, is the challenge.
    let holder = auth.as_ref().map(mcp_session::holder);
    let mut caller = mcp_session::Caller {
        protocol_header,
        ..mcp_session::Caller::default()
    };
    if let Some(id) = mcp_session::clean_id(header_text(&headers, "mcp-session-id").as_deref()) {
        match mcp_session::join(&st, &id, holder.as_deref()).await {
            mcp_session::Join::Joined(facts) => {
                caller.client = Some(facts);
                caller.session_hash = mcp_session::digest(&st, &id);
            }
            mcp_session::Join::Unknown => {}
            mcp_session::Join::Bound => return Ok(challenge(&st)),
        }
    }
    let opened = match mcp_session::from_initialize(&payload, negotiate) {
        Some(mut facts) => {
            facts.holder = holder;
            let id = mcp_session::open(&st, &facts).await;
            caller.session_hash = mcp_session::digest(&st, &id);
            caller.client = Some(facts);
            Some(id)
        }
        None => None,
    };

    let mut response = mcp_session::scope(caller, answer(&st, auth.as_ref(), payload)).await;
    if let Some(id) = opened {
        if let Ok(value) = HeaderValue::from_str(&id) {
            response.headers_mut().insert("mcp-session-id", value);
        }
    }
    Ok(response)
}

/// `DELETE /api/mcp`: end the session the `Mcp-Session-Id` header names.
async fn end_session(
    State(st): State<AppState>,
    auth: std::result::Result<AuthUser, ApiError>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let auth = match program(&st, auth, &headers)? {
        Ok(auth) => auth,
        Err(challenge) => return Ok(challenge),
    };
    match mcp_session::clean_id(header_text(&headers, "mcp-session-id").as_deref()) {
        Some(id) => {
            mcp_session::close(&st, &id, &mcp_session::holder(&auth)).await;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        None => Ok(StatusCode::BAD_REQUEST.into_response()),
    }
}

/// The caller when it is a program holding a key or an OAuth token; the `401`
/// challenge otherwise. An authentication failure other than a missing or bad
/// credential (a store that is down) is the outer error.
fn program(
    st: &AppState,
    auth: std::result::Result<AuthUser, ApiError>,
    headers: &HeaderMap,
) -> Result<std::result::Result<AuthUser, Response>, ApiError> {
    let auth = match auth {
        Ok(auth) => auth,
        Err(e) if e.status() == StatusCode::UNAUTHORIZED => return Ok(Err(challenge(st))),
        Err(e) => return Err(e),
    };
    // `AuthUser` carries a grant for a key and for an OAuth token, and the
    // first two checks pass only for those, so the third never fails in
    // practice. It is checked rather than assumed: a grantless caller here
    // would be reading with a person's whole authority.
    if require_credential(headers).is_err() || !is_program(&auth) || auth.key.is_none() {
        return Ok(Err(challenge(st)));
    }
    Ok(Ok(auth))
}

/// A trimmed, non-empty header value.
pub(crate) fn header_text(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// The `401` that tells an MCP client where to get a token.
fn challenge(st: &AppState) -> Response {
    let mut response = (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": {
            "code": "unauthorized",
            "message": "the MCP endpoint takes an API key (`Authorization: Bearer mfg_...`) or an OAuth access token. \
                A client that supports MCP sign-in opens it by itself; a person makes a key under Your account, API keys: \
                https://micaforge.com/docs/api/mcp-server.md",
        }})),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&super::oauth::www_authenticate(st)) {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// True for a key or an OAuth token, the two credentials a program holds.
fn is_program(auth: &AuthUser) -> bool {
    matches!(auth.method, AuthMethod::ApiKey(_) | AuthMethod::OAuth(_))
}

/// True when every member of `payload` is one of [`OPEN_METHODS`].
fn open_to_anyone(payload: &Value) -> bool {
    let open = |item: &Value| {
        item.get("method")
            .and_then(Value::as_str)
            .is_some_and(|method| OPEN_METHODS.contains(&method))
    };
    match payload {
        Value::Array(items) => !items.is_empty() && items.iter().all(open),
        item => open(item),
    }
}

/// Answer a request of the 2026-07-28 revision: one request, and no session.
async fn answer_modern(
    st: &AppState,
    auth: Option<&AuthUser>,
    payload: &Value,
    protocol_header: Option<String>,
) -> Response {
    let caller = mcp_session::Caller {
        client: Some(mcp_modern::client(payload)),
        protocol_header,
        ..mcp_session::Caller::default()
    };
    let Some(mut reply) = mcp_session::scope(caller, dispatch(st, auth, payload)).await else {
        return accepted();
    };
    let method = payload["method"].as_str().unwrap_or_default();
    let status = mcp_modern::finish(method, &mut reply);
    (status, Json(reply)).into_response()
}

/// Answer a parsed payload: one request or a batch. `auth` is `None` only for
/// a payload [`open_to_anyone`].
async fn answer(st: &AppState, auth: Option<&AuthUser>, payload: Value) -> Response {
    match payload {
        Value::Array(items) if items.is_empty() => {
            let err = RpcError::protocol(INVALID_REQUEST, "a batch must hold at least one call");
            json_response(rpc_fail(Value::Null, &err))
        }
        Value::Array(items) => {
            let mut replies = Vec::with_capacity(items.len());
            for item in &items {
                if let Some(reply) = dispatch(st, auth, item).await {
                    replies.push(reply);
                }
            }
            // A batch of nothing but notifications gets no body, per JSON-RPC.
            if replies.is_empty() {
                accepted()
            } else {
                json_response(Value::Array(replies))
            }
        }
        item @ Value::Object(_) => match dispatch(st, auth, &item).await {
            Some(reply) => json_response(reply),
            None => accepted(),
        },
        _ => {
            let err = RpcError::protocol(
                INVALID_REQUEST,
                "a JSON-RPC request is an object, or an array of objects",
            );
            json_response(rpc_fail(Value::Null, &err))
        }
    }
}

/// Answer one member of a batch, or `None` when it was a notification.
async fn dispatch(st: &AppState, auth: Option<&AuthUser>, item: &Value) -> Option<Value> {
    // A member with no `id` is a notification: it is never answered, and the
    // only notifications MCP defines from a client (`initialized`, a
    // cancellation) need nothing done here, so the whole member is a no-op.
    let id = item.get("id")?.clone();

    if item.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_fail(
            id,
            &RpcError::protocol(INVALID_REQUEST, "`jsonrpc` must be exactly \"2.0\""),
        ));
    }

    let Some(method) = item.get("method").and_then(Value::as_str) else {
        return Some(rpc_fail(
            id,
            &RpcError::protocol(INVALID_REQUEST, "a request needs a `method`"),
        ));
    };

    let params = item.get("params").cloned().unwrap_or(Value::Null);
    let started = mcp_meter::start(method);

    // The Micaforge code behind an `isError` tool result, for the measurement.
    let mut tool_error: Option<&'static str> = None;
    let outcome = match method {
        "initialize" => Ok(initialize_result(&params)),
        "server/discover" => Ok(mcp_modern::discover(capabilities(), INSTRUCTIONS)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => match auth {
            Some(auth) => call_tool(st, auth, &params).await.map(|answer| {
                tool_error = answer.tool_error;
                answer.result
            }),
            None => Err(RpcError::protocol(
                ERR_UNAUTHORIZED,
                "`tools/call` takes an API key or an OAuth access token",
            )),
        },
        "prompts/list" => Ok(mcp_prompts::list()),
        "prompts/get" => {
            mcp_prompts::get(&params).map_err(|m| RpcError::protocol(INVALID_PARAMS, m))
        }
        "resources/list" => Ok(mcp_resources::list()),
        "resources/templates/list" => Ok(mcp_resources::templates()),
        "resources/read" => {
            mcp_resources::read(&params).map_err(|(code, m)| RpcError::protocol(code, m))
        }
        other => Err(RpcError::protocol(
            METHOD_NOT_FOUND,
            format!("`{other}` is not a method this server implements; it answers {METHODS}"),
        )),
    };

    if let Some(started) = started {
        let class = match &outcome {
            Err(e) => e.class(),
            Ok(_) => String::new(),
        };
        let ended = match (&outcome, tool_error) {
            (Ok(result), Some(code)) => mcp_meter::Ended::ToolError(result, code),
            (Ok(result), None) => mcp_meter::Ended::Answered(result),
            (Err(e), _) => mcp_meter::Ended::Failed {
                code: e.code,
                class: &class,
            },
        };
        let caller = mcp_session::current();
        mcp_meter::record(st, caller.as_ref(), method, &params, started, ended);
    }

    Some(match outcome {
        Ok(result) => rpc_ok(id, result),
        Err(error) => rpc_fail(id, &error),
    })
}

/// A JSON-RPC body always travels with `200`; the error is inside it.
pub(crate) fn json_response(value: Value) -> Response {
    (StatusCode::OK, Json(value)).into_response()
}

/// Nothing to say: a notification, or a batch of them.
pub(crate) fn accepted() -> Response {
    StatusCode::ACCEPTED.into_response()
}

/// Insist on a bearer credential rather than a browser session.
///
/// The `AuthUser` extractor has already established *that* the caller is
/// authenticated; this establishes *how*. See the module note.
fn require_credential(headers: &HeaderMap) -> micaforge_core::Result<()> {
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    let mut parts = raw.splitn(2, ' ');
    let scheme = parts.next().unwrap_or_default();
    let token = parts.next().unwrap_or_default().trim();

    let known = token.starts_with("mfg_") || token.starts_with(super::oauth::ACCESS_PREFIX);
    if scheme.eq_ignore_ascii_case("bearer") && known {
        Ok(())
    } else {
        Err(Error::Unauthorized(
            "the MCP endpoint takes an API key or an OAuth access token".to_string(),
        ))
    }
}

/// The one thing this module needs from the shared authentication extractor.
///
/// Isolated in a function on purpose. Everything downstream is scoped to this
/// identity, so if the extractor ever changes how it names the authenticated
/// user, exactly one line here changes with it.
pub(crate) fn acting_user(auth: &AuthUser) -> Uuid {
    auth.user.id
}

/// The grant the credential carries.
///
/// Every program credential carries one ([`handle`] refuses any that does
/// not), so a missing grant here is a fault, refused rather than served.
pub(crate) fn grant_of(auth: &AuthUser) -> micaforge_core::Result<&KeyGrant> {
    auth.key
        .as_ref()
        .ok_or_else(|| Error::Unauthorized("the MCP endpoint takes a key or a token".to_string()))
}

/// Refuse a write without `manage:write`.
pub(crate) fn require_write(auth: &AuthUser) -> micaforge_core::Result<()> {
    if grant_of(auth)?.has_scope("manage:write") {
        Ok(())
    } else {
        Err(Error::Forbidden(
            "this tool writes, and this credential does not hold the `manage:write` scope"
                .to_string(),
        ))
    }
}

// ---------------------------------------------------------------------------
// initialize
// ---------------------------------------------------------------------------

/// What an agent has to know before the first number.
///
/// This is not filler. An agent reading these numbers has two ways to be badly
/// wrong about them, mistaking crawler traffic for readers and reading a
/// Citation Gap ratio as a performance score, and this is the only place to
/// say so before the first call is made.
const INSTRUCTIONS: &str = "Micaforge is cookieless web and product analytics that treats machine \
readers as a first-class audience. Two things to hold on to before reading any number here. \
First, `audience` selects the population: `human` (people in browsers, the default), `agent` \
(named crawlers and AI fetchers), or `all`. A tool called without it reports on people only. \
Second, the Citation Gap compares `agent_fetches` (how much AI agents took from a URL) with \
`answer_arrivals` (how many readers came back to it from an answer engine). A high ratio is \
not success; it means the page is being consumed without returning readers. Every verdict is \
drawn against thresholds that travel with the answer. Start with `list_sites` to learn the \
numeric site ids every other tool needs, and `get_site_schema` to learn the event names, \
property keys, flags and campaigns a site has. `run_report` answers most questions: up to \
four dimensions, several metrics, conditions on both, ordering, paging, totals and the \
comparison window. A failed call says how to fix it. The prompts are ready-made analyses. \
`ask` answers a question in plain words with the queries it ran. If something in Micaforge \
itself is broken, confusing or missing, report it with `submit_feedback`.";

/// What this server offers.
fn capabilities() -> Value {
    json!({
        "tools": { "listChanged": false },
        "prompts": { "listChanged": false },
        "resources": { "listChanged": false, "subscribe": false },
    })
}

/// Which software answers.
pub(crate) fn server_info() -> Value {
    json!({
        "name": mcp_meter::SERVER_NAME,
        "title": "Micaforge",
        "version": env!("CARGO_PKG_VERSION"),
        "websiteUrl": WEBSITE_URL,
        "icons": [{ "src": ICON_URL, "mimeType": "image/svg+xml", "sizes": ["any"] }],
    })
}

/// What the server tells a client on connection.
fn initialize_result(params: &Value) -> Value {
    let version = negotiate(params.get("protocolVersion").and_then(Value::as_str));
    json!({
        "protocolVersion": version,
        "capabilities": capabilities(),
        "serverInfo": server_info(),
        "instructions": INSTRUCTIONS,
    })
}

// ---------------------------------------------------------------------------
// tools/list
// ---------------------------------------------------------------------------

/// The wire names of every dimension, for a tool description.
///
/// Written out rather than left as "see the docs": the model choosing a
/// dimension has only this string to choose from, and a wrong guess costs a
/// round trip and an error.
pub(crate) const DIMENSION_NAMES: &str = "pathname, entry_path, exit_path, hostname, page_title, \
querystring, hash, referrer, referrer_host, channel, source, utm_source, utm_medium, \
utm_campaign, utm_term, utm_content, browser, browser_version, os, os_version, device_type, \
screen_class, language, timezone, country, region, city, asn_org, is_datacenter, event_name, \
goal, visitor_id, identified_id, experiment, variant, revenue, agent_id, operator, purpose, \
verified, robots_allowed, status, content_type, format, and the open forms `props.<key>` \
and `flag.<key>`";

/// The query-envelope properties every site-scoped tool accepts.
///
/// One function so that the twelve schemas cannot drift from each other or from
/// `docs/CONTRACT.md` §3.1.
fn envelope_properties() -> Map<String, Value> {
    let mut props = Map::new();

    props.insert(
        "site".to_string(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": 65535,
            "description": "Numeric site id, from `list_sites`. Required."
        }),
    );
    props.insert(
        "range".to_string(),
        json!({
            "type": "string",
            "pattern": "^(today|yesterday|mtd|ytd|all|[0-9]+(h|d|mo))$",
            "default": "24h",
            "description": "The window, in the site's timezone: today, yesterday, mtd, ytd, all, or \
        a length such as 24h, 7d, 30d, 12mo. Ignored when `start` is given."
        }),
    );
    props.insert(
        "start".to_string(),
        json!({
            "type": "string",
            "description": "ISO-8601 date or timestamp where the window starts."
        }),
    );
    props.insert(
        "end".to_string(),
        json!({
            "type": "string",
            "description": "Where it ends. A bare date includes that day. Needs `start`; defaults to now."
        }),
    );
    props.insert(
        "compare".to_string(),
        json!({
            "type": "string",
            "enum": ["none", "previous", "year"],
            "default": "none",
            "description": "The earlier window to report beside this one."
        }),
    );
    props.insert(
        "tz".to_string(),
        json!({ "type": "string", "description": "IANA timezone. Defaults to the site's own." }),
    );
    props.insert(
        "granularity".to_string(),
        json!({
            "type": "string",
            "enum": ["minute", "hour", "day", "week", "month"],
            "description": "Bucket width of a series. Chosen from the window when omitted."
        }),
    );
    props.insert("filters".to_string(), filter_schema());
    props.insert(
        "audience".to_string(),
        json!({
            "type": "string",
            "enum": ["human", "agent", "all"],
            "default": "human",
            "description": "Who to count: `human` is people (the default), `agent` is AI crawlers \
        and fetchers, `all` is both."
        }),
    );
    props.insert(
        "limit".to_string(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": MAX_TOOL_ROWS,
            "default": 100,
            "description": "Rows per page for list results."
        }),
    );
    props.insert(
        "page".to_string(),
        json!({
            "type": "integer",
            "minimum": 1,
            "default": 1,
            "description": "1-based page number."
        }),
    );

    props
}

/// The `filters` property, spelled out as real JSON Schema.
///
/// It names the common dimensions and not every one: this text is in most
/// tools, and a client keeps the whole list in its context.
fn filter_schema() -> Value {
    let conditions = json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {
                "dimension": { "type": "string" },
                "op": {
                    "type": "string",
                    "enum": [
                        "is", "is_not", "contains", "not_contains", "starts_with", "ends_with",
                        "gt", "lt", "gte", "lte", "matches", "is_set", "is_not_set"
                    ]
                },
                "value": { "description": "A string, a number or an array of them. None for `is_set` and `is_not_set`." }
            },
            "required": ["dimension", "op"],
            "additionalProperties": false
        }
    });
    json!({
        "description": "Conditions that must all hold, or {\"logic\":\"or\",\"filters\":[…]} for \
    alternatives. Common dimensions: pathname, entry_path, hostname, channel, source, referrer_host, \
    utm_source, utm_campaign, country, device_type, browser, event_name, `props.<key>`, agent_id, \
    operator, purpose; `get_breakdown` lists all. `channel` is direct, search, answer_engine (AI \
    answers), social, referral, email, paid or internal.",
        "anyOf": [
            conditions,
            {
                "type": "object",
                "properties": {
                    "logic": { "type": "string", "enum": ["and", "or"] },
                    "filters": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["logic", "filters"],
                "additionalProperties": false
            }
        ]
    })
}

/// Say on a tool's own schema that some shared arguments change nothing there,
/// so that a model does not read a promise into them. They are still taken.
pub(super) fn without_effect(mut tool: Value, arguments: &[&str], why: &str) -> Value {
    for argument in arguments {
        tool["inputSchema"]["properties"][*argument] =
            json!({ "description": format!("No effect here: {why}.") });
    }
    tool
}

/// Build one tool definition over the shared envelope schema.
pub(super) fn envelope_tool(
    name: &str,
    description: &str,
    extra: &[(&str, Value)],
    extra_required: &[&str],
) -> Value {
    let mut props = envelope_properties();
    for (key, schema) in extra {
        props.insert((*key).to_string(), schema.clone());
    }

    let mut required = vec![Value::String("site".to_string())];
    required.extend(
        extra_required
            .iter()
            .map(|r| Value::String((*r).to_string())),
    );

    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": Value::Object(props),
            "required": Value::Array(required),
            "additionalProperties": false
        }
    })
}

/// Every tool: this module's reads, then the other areas', each with its
/// title and behaviour hints. Built once.
fn tool_definitions() -> &'static [Value] {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        core_tools()
            .into_iter()
            .chain(extension_tools())
            .map(mcp_shape::finish_tool)
            .collect()
    })
}

/// The twelve read tools, in the order a caller would sensibly meet them.
fn core_tools() -> Vec<Value> {
    let metric_enum = json!([
        "visitors",
        "sessions",
        "pageviews",
        "bounce_rate",
        "avg_duration",
        "median_duration",
        "views_per_session",
        "events",
        "conversions",
        "conversion_rate",
        "revenue",
        "agent_fetches",
        "agent_bytes",
        "unique_agents",
        "answer_arrivals",
        "gap_ratio"
    ]);

    let dimension_schema = json!({
        "type": "string",
        "description": format!("The column to group by. One of: {DIMENSION_NAMES}."),
    });

    let metrics_schema = json!({
        "type": "array",
        "items": { "type": "string", "enum": metric_enum },
        "description": "Which metrics to compute for each row. Defaults to visitors and pageviews.",
    });

    let tools = vec![
        json!({
            "name": "list_sites",
            "description": "List the sites this key can read, with the numeric `site` id every \
        other tool needs, plus each site's domain and timezone. Call this first.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        envelope_tool(
            "get_overview",
            "Headline totals for a window: visitors, sessions, pageviews, bounce rate, average \
session duration and views per session, each with its change against the comparison window.",
            &[],
            &[],
        ),
        envelope_tool(
            "get_timeseries",
            "One metric bucketed over time, plus the comparison series when `compare` is set. \
Use `metric: \"agent_fetches\"` for crawl volume and `metric: \"gap_ratio\"` for the Citation \
Gap over time.",
            &[(
                "metric",
                json!({
                    "type": "string",
                    "enum": metric_enum,
                    "default": "visitors",
                    "description": "The metric to plot. The metric chooses the trace: \
                `visitors` is always human, `agent_fetches` is always the agent trace, `gap_ratio` reads both."
                }),
            )],
            &[],
        ),
        envelope_tool(
            "get_breakdown",
            "Ranked rows for one dimension, with metrics and each row's share of the total. \
The general-purpose table behind most questions of the form \"which X drove the most Y\".",
            &[
                ("dimension", dimension_schema.clone()),
                ("metrics", metrics_schema.clone()),
            ],
            &["dimension"],
        ),
        envelope_tool(
            "get_pages",
            "Pages with their entries, exits, scroll depth and time on page.",
            &[],
            &[],
        ),
        envelope_tool(
            "get_sources",
            "Acquisition as a hierarchy: channels, then sources, then campaigns. Answer engines \
(ChatGPT, Perplexity, Claude, Gemini, Copilot) are a top-level channel beside search, not a \
kind of referral.",
            &[],
            &[],
        ),
        envelope_tool(
            "get_agent_overview",
            "Agent traffic for a window: fetches, how many distinct named agents, what share of \
those fetches verified against the operator's published addresses, bytes served, and the \
busiest operators and purposes. Always reports the agent trace whatever `audience` says.",
            &[],
            &[],
        ),
        envelope_tool(
            "get_agent_coverage",
            "Crawl coverage per URL: first crawl, last crawl, fetch count, how stale the crawl \
is against the page's last modification, and which agents fetched it. Built from the content \
register, so a page nothing has ever crawled appears with a zero — which is usually the row \
worth finding.",
            &[],
            &[],
        ),
        envelope_tool(
            "get_citation_gap",
            "The Citation Gap. For each URL, how many times AI agents fetched it beside how many \
readers arrived at it from an answer engine, with the ratio and a verdict: `extracted` (taken \
with nothing coming back), `compounding` (the exchange is working), `invisible` (returning \
readers on almost no crawl trace) or `quiet` (no signal yet). Use `view: \"summary\"` for the \
site-level totals and trend instead of the per-URL table.",
            &[(
                "view",
                json!({
                    "type": "string",
                    "enum": ["pages", "summary"],
                    "default": "pages",
                    "description": "`pages` for the per-URL table, `summary` for site totals, \
                the trend and the verdict split."
                }),
            )],
            &[],
        ),
        envelope_tool(
            "get_policy_violations",
            "Agents that fetched a path the site's own robots.txt disallowed them, per agent and \
per path. `compliance` is `violation` only when at least one of those fetches came from an \
address the operator publishes; otherwise it is `unverified`, because a user-agent string is a \
claim and not a fact. Both counts are on every row.",
            &[],
            &[],
        ),
        envelope_tool(
            "get_content_decay",
            "Pages whose human traffic fell sharply while agent traffic held or grew: the \
content the machines still read and people no longer do. Always measured against the window \
immediately before the one requested.",
            &[],
            &[],
        ),
        envelope_tool(
            "run_query",
            "The general query console. With a `dimension` it returns a ranked breakdown for the \
metrics asked for; without one it returns the headline totals. Combine with `filters` and \
`audience` for questions the named tools do not cover.",
            &[("dimension", dimension_schema), ("metrics", metrics_schema)],
            &[],
        ),
    ];
    let tools = tools.into_iter().map(|tool| {
        let why = match tool["name"].as_str() {
            Some("get_agent_overview" | "get_agent_coverage" | "get_policy_violations") => {
                "this report always counts AI crawlers and fetchers"
            }
            Some("get_citation_gap" | "get_content_decay") => {
                "this report always compares AI crawlers with people"
            }
            _ => return tool,
        };
        without_effect(tool, &["audience"], why)
    });
    // Titles the tool name does not spell well on its own.
    tools
        .map(|mut tool| {
            let title = match tool["name"].as_str() {
                Some("get_timeseries") => Some("Time series"),
                Some("get_citation_gap") => Some("Citation Gap"),
                Some("run_query") => Some("Query console"),
                _ => None,
            };
            if let Some(title) = title {
                tool["title"] = json!(title);
            }
            tool
        })
        .collect()
}

// ---------------------------------------------------------------------------
// tools/call
// ---------------------------------------------------------------------------

/// A tool call's answer, and the Micaforge code behind it when it is an
/// `isError` result.
struct ToolAnswer {
    result: Value,
    tool_error: Option<&'static str>,
}

/// Run one tool and wrap its payload in an MCP tool result.
///
/// An unknown tool is a protocol error, as the specification asks. A failure
/// the model can fix is an `isError` result; any other is a JSON-RPC error.
async fn call_tool(
    st: &AppState,
    auth: &AuthUser,
    params: &Value,
) -> std::result::Result<ToolAnswer, RpcError> {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err(RpcError::protocol(
            INVALID_PARAMS,
            "`tools/call` needs the tool's `name`",
        ));
    };
    let Some(tool) = tool_definitions().iter().find(|t| t["name"] == name) else {
        return Err(RpcError {
            code: INVALID_PARAMS,
            message: format!("unknown tool `{name}`; call `tools/list` for the tools"),
            data: Some(json!({ "code": "unknown_tool", "tool": name })),
        });
    };

    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(args @ Value::Object(_)) => args.clone(),
        Some(_) => {
            return Err(RpcError::protocol(
                INVALID_PARAMS,
                "`arguments` must be an object",
            ))
        }
    };

    let outcome = match mcp_shape::only_known(tool, &arguments) {
        Err(unknown) => Err(unknown),
        Ok(()) => match call_extension(st, auth, name, &arguments).await {
            Some(done) => done,
            None => run_tool(st, auth, name, &arguments).await,
        },
    };
    match outcome {
        Ok(payload) => Ok(ToolAnswer {
            result: mcp_shape::success(payload),
            tool_error: None,
        }),
        Err(e) => match mcp_shape::tool_error(&e) {
            Some(result) => Ok(ToolAnswer {
                result,
                tool_error: Some(e.code()),
            }),
            None => Err(rpc_error_from(name, e)),
        },
    }
}

/// Dispatch to the query engine.
///
/// Every branch below is the same function the matching HTTP endpoint calls.
/// The tools are a second front door onto the reports, never a second
/// implementation of them.
async fn run_tool(
    st: &AppState,
    auth: &AuthUser,
    name: &str,
    args: &Value,
) -> micaforge_core::Result<Value> {
    if name == "list_sites" {
        return list_sites(st, acting_user(auth), grant_of(auth)?).await;
    }

    // Authorisation happens before the envelope is even built, so an
    // unreachable site cannot be probed through a malformed time range.
    let site = authorize_site(st, auth, site_argument(args)?).await?;
    if let Some(result) =
        super::mcp_monitoring::call(st, acting_user(auth), &site, name, args).await
    {
        return result;
    }
    if let Some(result) = super::mcp_search::call(st, &site, name, args).await {
        return result;
    }
    if let Some(result) = super::mcp_github::call_site(st, &site, name, args).await {
        return result;
    }
    if let Some(result) = super::mcp_servers::call(st, acting_user(auth), &site, name, args).await {
        return result;
    }
    if let Some(result) = super::mcp_report::call(st, &site, name, args).await {
        return result;
    }
    if let Some(result) = super::mcp_funnel::call(st, &site, name, args).await {
        return result;
    }
    if let Some(result) = super::mcp_realtime::call(st, &site, name, args).await {
        return result;
    }
    if let Some(result) = super::mcp_site::call(st, &site, name, args).await {
        return result;
    }
    if let Some(result) = super::mcp_behaviour::call(st, &site, name, args).await {
        return result;
    }
    let env = envelope_from_args(&site, args)?;

    match name {
        "get_overview" => json_body(&stats::overview(&st.ch, &env).await?),

        "get_timeseries" => {
            let metric = metric_argument(args)?;
            json_body(&stats::timeseries(&st.ch, &env, metric, None).await?)
        }

        "get_breakdown" => {
            let dimension = dimension_argument(args, true)?
                .ok_or_else(|| Error::validation("dimension", "is required"))?;
            let metrics = metrics_argument(args)?;
            json_body(&stats::breakdown(&st.ch, &env, &dimension, &metrics).await?)
        }

        "get_pages" => json_body(&stats::pages(&st.ch, &env).await?),

        "get_sources" => json_body(&stats::sources(&st.ch, &env).await?),

        "get_agent_overview" => {
            let env = agent_envelope(env);
            json_body(&agents_q::overview(&st.ch, &env).await?)
        }

        "get_agent_coverage" => {
            let env = agent_envelope(env);
            json_body(&agents_q::coverage(&st.ch, &env).await?)
        }

        "get_citation_gap" => match args.get("view").and_then(Value::as_str).unwrap_or("pages") {
            "pages" => json_body(&gap::by_page(&st.ch, &env).await?),
            "summary" => json_body(&gap::summary(&st.ch, &env).await?),
            other => Err(Error::validation(
                "view",
                format!("`{other}` is not a view; expected `pages` or `summary`"),
            )),
        },

        "get_policy_violations" => {
            let env = agent_envelope(env);
            json_body(&super::policy::violations_report(st, &env).await?)
        }

        "get_content_decay" => json_body(&gap::decay(&st.ch, &env).await?),

        "run_query" => match dimension_argument(args, false)? {
            Some(dimension) => {
                let metrics = metrics_argument(args)?;
                json_body(&stats::breakdown(&st.ch, &env, &dimension, &metrics).await?)
            }
            // No dimension is a legitimate query: "the totals, under these
            // filters, for this audience".
            None => json_body(&stats::overview(&st.ch, &env).await?),
        },

        other => Err(Error::validation(
            "name",
            format!("`{other}` is not a tool this server offers; call `tools/list`"),
        )),
    }
}

/// The sites this caller may read.
///
/// Deliberately does not return the internal UUID. An MCP client only ever needs
/// the numeric `site` the envelope takes, and a identifier nothing consumes is
/// an identifier that leaks.
async fn list_sites(st: &AppState, user: Uuid, grant: &KeyGrant) -> micaforge_core::Result<Value> {
    let sites = sites::list_sites_for_user(&st.pg, user).await?;
    let rows: Vec<Value> = sites
        .iter()
        .filter(|site| grant.permits_site(site.org_id, site.id))
        .map(|site| {
            json!({
                "site": site.site_id_u16(),
                "name": site.name,
                "domain": site.domain,
                "timezone": site.timezone,
                "public": site.public,
                "created_at": site.created_at,
            })
        })
        .collect();
    Ok(Value::Array(rows))
}

/// Resolve a numeric site id and prove the caller may read it.
///
/// A site the caller cannot reach is reported as missing rather than forbidden,
/// which is the same answer the REST surface gives for the same reason: with
/// 65,535 possible ids, a `403` would turn this endpoint into a way to enumerate
/// every site on the install.
///
/// Two gates. The key's grant (its organisation, and its site when it has one),
/// checked here explicitly; then the owner's role on the site through the same
/// function the REST surface uses, which also applies the grant.
pub(crate) async fn authorize_site(
    st: &AppState,
    auth: &AuthUser,
    site_id: u16,
) -> micaforge_core::Result<Site> {
    let user = acting_user(auth);
    let grant = grant_of(auth)?;
    let missing = || Error::not_found(format!("site {site_id}"));
    let site = sites::get_by_site_id(&st.pg, site_id).await?;

    if !grant.permits_site(site.org_id, site.id) {
        return Err(missing());
    }
    match crate::routes::sites::effective_site_role(&st.pg, &site, user).await {
        Ok(_) => Ok(site),
        Err(Error::NotFound(_)) => Err(missing()),
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------
// Arguments
// ---------------------------------------------------------------------------

/// The `site` argument, accepting the number or its string spelling.
///
/// Models write `"site": "1"` often enough that refusing it would cost a round
/// trip to teach a lesson nobody learns.
pub(crate) fn site_argument(args: &Value) -> micaforge_core::Result<u16> {
    let raw = args
        .get("site")
        .ok_or_else(|| Error::validation("site", "is required; call `list_sites` first"))?;

    let number = match raw {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    };

    match number {
        Some(n) if n >= 1 && n <= u64::from(u16::MAX) => Ok(n as u16),
        _ => Err(Error::validation("site", "must be a numeric site id")),
    }
}

/// Build the query envelope from a tool's arguments.
///
/// The same resolution the HTTP envelope extractor performs, over JSON instead
/// of a query string, so a tool call and a dashboard request asking for `7d`
/// mean the same seven days.
pub(crate) fn envelope_from_args(
    site: &Site,
    args: &Value,
) -> micaforge_core::Result<QueryEnvelope> {
    let tz = match string_argument(args, "tz") {
        Some(raw) => raw
            .parse::<Tz>()
            .map_err(|_| Error::validation("tz", format!("`{raw}` is not an IANA timezone")))?,
        // A site whose stored zone will not parse is a configuration fault, not
        // a reason to refuse the read: UTC is wrong by hours at worst, and an
        // error here would take the whole site's analytics offline.
        None => site.timezone.parse::<Tz>().unwrap_or(chrono_tz::UTC),
    };

    let range = time::resolve_range(
        string_argument(args, "range"),
        string_argument(args, "start"),
        string_argument(args, "end"),
        tz,
    )?;

    let mut env = QueryEnvelope::new(site.site_id_u16(), range);

    if let Some(raw) = string_argument(args, "compare") {
        env.compare = Compare::parse(raw)?;
    }
    if let Some(raw) = string_argument(args, "granularity") {
        env.granularity =
            micaforge_core::time::fit_granularity(&env.range, Granularity::parse(raw)?);
    }
    if let Some(raw) = string_argument(args, "audience") {
        env.audience = Audience::parse(raw)?;
    }

    if let Some(raw) = args.get("filters").filter(|value| !value.is_null()) {
        // Re-serialised rather than deserialised here, so that the one parser in
        // `micaforge_core::filters` decides what a filter is for this endpoint
        // too, including its depth and size limits.
        let text = serde_json::to_string(raw)
            .map_err(|e| Error::validation("filters", format!("could not be read: {e}")))?;
        let group = filters::parse_filters(&text)?;
        if !group.is_empty() {
            env.filters = Some(group);
        }
    }

    if let Some(limit) = args.get("limit").and_then(Value::as_u64) {
        env.limit = limit.clamp(1, u64::from(MAX_TOOL_ROWS)) as u32;
    } else {
        env.limit = env.limit.min(MAX_TOOL_ROWS);
    }
    if let Some(page) = args.get("page").and_then(Value::as_u64) {
        env.page = page.clamp(1, u64::from(u32::MAX)) as u32;
    }

    Ok(env)
}

/// A trimmed, non-empty string argument.
pub(crate) fn string_argument<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// The `metric` argument for `get_timeseries`.
fn metric_argument(args: &Value) -> micaforge_core::Result<Metric> {
    match string_argument(args, "metric") {
        Some(raw) => Metric::parse(raw),
        None => Ok(Metric::Visitors),
    }
}

/// The `metrics` list for a breakdown.
///
/// An empty or absent list is the two numbers every breakdown table shows,
/// rather than an error: a caller who did not say what to count still asked a
/// meaningful question.
fn metrics_argument(args: &Value) -> micaforge_core::Result<Vec<Metric>> {
    let Some(items) = args.get("metrics").and_then(Value::as_array) else {
        return Ok(vec![Metric::Visitors, Metric::Pageviews]);
    };

    let mut metrics = Vec::with_capacity(items.len());
    for item in items {
        let raw = item
            .as_str()
            .ok_or_else(|| Error::validation("metrics", "each entry must be a metric name"))?;
        metrics.push(Metric::parse(raw)?);
    }

    if metrics.is_empty() {
        metrics.push(Metric::Visitors);
        metrics.push(Metric::Pageviews);
    }
    Ok(metrics)
}

/// The `dimension` argument, when the tool takes one.
///
/// `required` only changes the message: a missing dimension on `run_query` is a
/// legitimate request for totals, and on `get_breakdown` it is a mistake worth
/// naming.
fn dimension_argument(args: &Value, required: bool) -> micaforge_core::Result<Option<Dimension>> {
    match string_argument(args, "dimension") {
        Some(raw) => Ok(Some(Dimension::parse(raw)?)),
        None if required => Err(Error::validation(
            "dimension",
            "is required; call `tools/list` for the accepted names",
        )),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bearer_key_or_oauth_token_is_accepted() {
        let mut headers = HeaderMap::new();
        assert!(require_credential(&headers).is_err());

        headers.insert(header::AUTHORIZATION, "Bearer mfg_abc123".parse().unwrap());
        assert!(require_credential(&headers).is_ok());

        headers.insert(header::AUTHORIZATION, "Bearer mfo_abc123".parse().unwrap());
        assert!(require_credential(&headers).is_ok());

        // The scheme is case-insensitive; the token prefix is not optional.
        headers.insert(header::AUTHORIZATION, "bearer mfg_abc123".parse().unwrap());
        assert!(require_credential(&headers).is_ok());

        headers.insert(header::AUTHORIZATION, "Bearer sess_abc123".parse().unwrap());
        assert!(require_credential(&headers).is_err());

        // A refresh token is not an access token.
        headers.insert(header::AUTHORIZATION, "Bearer mfr_abc123".parse().unwrap());
        assert!(require_credential(&headers).is_err());

        headers.insert(header::AUTHORIZATION, "Basic bWZnXw==".parse().unwrap());
        assert!(require_credential(&headers).is_err());
    }

    #[test]
    fn the_protocol_revision_is_negotiated() {
        let chosen = |asked: Value| {
            initialize_result(&json!({ "protocolVersion": asked }))["protocolVersion"].clone()
        };
        assert_eq!(chosen(json!("2024-11-05")), json!("2024-11-05"));
        assert_eq!(chosen(json!("2025-06-18")), json!("2025-06-18"));
        assert_eq!(chosen(json!("2025-11-25")), json!("2025-11-25"));
        assert_eq!(SUPPORTED_VERSIONS[0], "2025-11-25");
        // A revision this server does not speak gets its newest.
        assert_eq!(chosen(json!("1999-01-01")), json!(SUPPORTED_VERSIONS[0]));
        assert_eq!(
            initialize_result(&Value::Null)["protocolVersion"],
            json!(SUPPORTED_VERSIONS[0])
        );
    }

    #[test]
    fn initialize_offers_tools_prompts_and_resources() {
        let result = initialize_result(&json!({ "protocolVersion": "2025-11-25" }));
        let caps = &result["capabilities"];
        assert!(caps["tools"].is_object());
        assert!(caps["prompts"].is_object());
        assert!(caps["resources"].is_object());
        assert_eq!(result["serverInfo"]["name"], "micaforge");
        assert_eq!(result["serverInfo"]["websiteUrl"], "https://micaforge.com");
        assert_eq!(
            result["serverInfo"]["icons"][0]["src"],
            "https://micaforge.com/mark.svg"
        );
    }

    #[test]
    fn without_a_credential_a_client_may_only_connect_and_list() {
        let call = |method: &str| json!({ "jsonrpc": "2.0", "id": 1, "method": method });
        for method in OPEN_METHODS {
            assert!(open_to_anyone(&call(method)), "{method}");
        }
        for method in [
            "tools/call",
            "prompts/get",
            "resources/read",
            "completion/complete",
            "notifications/cancelled",
            "nonsense",
        ] {
            assert!(!open_to_anyone(&call(method)), "{method}");
        }
        // A batch is open only when every member is.
        assert!(open_to_anyone(&json!([call("ping"), call("tools/list")])));
        assert!(!open_to_anyone(&json!([
            call("tools/list"),
            call("tools/call")
        ])));
        assert!(!open_to_anyone(&json!([])));
        // A response or a scalar names no method.
        assert!(!open_to_anyone(
            &json!({ "jsonrpc": "2.0", "id": 1, "result": {} })
        ));
        assert!(!open_to_anyone(&json!("tools/list")));
    }

    #[test]
    fn a_site_id_arrives_as_a_number_or_as_its_spelling() {
        assert_eq!(site_argument(&json!({ "site": 7 })).unwrap(), 7);
        assert_eq!(site_argument(&json!({ "site": "7" })).unwrap(), 7);
        assert!(site_argument(&json!({})).is_err());
        assert!(site_argument(&json!({ "site": 0 })).is_err());
        assert!(site_argument(&json!({ "site": 70_000 })).is_err());
        assert!(site_argument(&json!({ "site": "docs" })).is_err());
    }

    #[test]
    fn every_tool_carries_a_usable_schema() {
        assert_eq!(core_tools().len(), 12);
        let tools = tool_definitions();

        let mut names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "tool names must be unique");

        for tool in tools {
            let name = tool["name"].as_str().expect("a tool has a name");
            assert!(!name.is_empty());
            assert!(
                tool["description"].as_str().is_some_and(|d| d.len() > 40),
                "{name} needs a description an agent can choose from"
            );
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert!(tool["inputSchema"]["properties"].is_object());
            // A misspelt argument is refused by this list ([`mcp_shape::only_known`]).
            assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name}");
        }

        // Every site-scoped read requires the site, and `list_sites` is the one
        // that cannot, because it is how a caller learns the ids.
        for tool in &core_tools() {
            let required = &tool["inputSchema"]["required"];
            if tool["name"] == "list_sites" {
                assert!(required.is_null());
            } else {
                assert!(
                    required
                        .as_array()
                        .is_some_and(|r| r.contains(&json!("site"))),
                    "{} must require a site",
                    tool["name"]
                );
            }
        }
    }

    #[test]
    fn a_schema_takes_what_its_words_promise() {
        let tools = tool_definitions();
        let of = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap();
        let shared = &of("get_pages")["inputSchema"]["properties"];
        // Any length of window, and a group as well as a list of conditions.
        assert!(shared["range"].get("enum").is_none());
        assert_eq!(shared["filters"]["anyOf"].as_array().unwrap().len(), 2);
        for channel in ["answer_engine", "search", "paid"] {
            assert!(micaforge_core::Channel::parse(channel).is_ok());
            assert!(shared["filters"]["description"]
                .as_str()
                .unwrap()
                .contains(channel));
        }
        for name in [
            "get_citation_gap",
            "get_agent_overview",
            "get_search_queries",
        ] {
            let audience = &of(name)["inputSchema"]["properties"]["audience"];
            assert!(
                audience["description"]
                    .as_str()
                    .unwrap()
                    .starts_with("No effect"),
                "{name}"
            );
        }
    }

    /// A client can keep the list in its context for the whole conversation.
    /// Each schema stays complete all the same: another client loads one tool
    /// at a time. So shorten a shared text before you raise the limit.
    #[test]
    fn the_tool_list_stays_small() {
        let size = json!(tool_definitions()).to_string().len();
        assert!(size < 115_000, "the tool list is {size} bytes");
    }

    #[test]
    fn tool_names_are_the_ones_the_contract_lists() {
        let names: Vec<String> = tool_definitions()
            .iter()
            .map(|t| t["name"].as_str().unwrap_or_default().to_string())
            .collect();

        for expected in [
            "list_sites",
            "get_overview",
            "get_timeseries",
            "get_breakdown",
            "get_pages",
            "get_sources",
            "get_agent_overview",
            "get_agent_coverage",
            "get_citation_gap",
            "get_policy_violations",
            "get_content_decay",
            "run_query",
            "ask",
            "submit_feedback",
            "list_my_feedback",
            "create_annotation",
            "list_annotations",
            "delete_annotation",
            "create_goal",
            "run_report",
            "run_funnel_report",
            "run_realtime_report",
            "get_site_schema",
            "get_site_details",
            "list_goals",
            "list_funnels",
            "list_segments",
            "get_retention",
            "get_journeys",
            "get_goal_conversions",
            "get_web_vitals",
            "list_errors",
        ] {
            assert!(names.iter().any(|n| n == expected), "missing {expected}");
        }
    }

    #[test]
    fn every_tool_has_a_title_and_all_four_hints() {
        const WRITES: [&str; 5] = ["create_", "update_", "delete_", "set_", "submit_"];
        for tool in tool_definitions() {
            let name = tool["name"].as_str().unwrap();
            assert!(
                tool["title"].as_str().is_some_and(|t| !t.is_empty()),
                "{name}"
            );
            let hints = &tool["annotations"];
            for hint in [
                "readOnlyHint",
                "destructiveHint",
                "idempotentHint",
                "openWorldHint",
            ] {
                assert!(hints[hint].is_boolean(), "{name} lacks {hint}");
            }
            let writes = WRITES.iter().any(|prefix| name.starts_with(prefix));
            assert_eq!(hints["readOnlyHint"], !writes, "{name}");
            if let Some(schema) = tool.get("outputSchema") {
                assert_eq!(schema["type"], "object", "{name}");
            }
        }
    }

    #[test]
    fn prompts_name_only_tools_that_exist() {
        let names: Vec<&str> = tool_definitions()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for prompt in mcp_prompts::list()["prompts"].as_array().unwrap() {
            let got = mcp_prompts::get(&json!({ "name": prompt["name"],
                "arguments": { "site": "1" } }))
            .unwrap();
            let text = got["messages"][0]["content"]["text"].as_str().unwrap();
            for named in text.split('`').skip(1).step_by(2) {
                let tool_like = ["get_", "list_", "run_"]
                    .iter()
                    .any(|p| named.starts_with(p));
                if tool_like {
                    assert!(names.contains(&named), "{} names {named}", prompt["name"]);
                }
            }
        }
    }

    #[test]
    fn a_failure_class_never_carries_the_message() {
        let protocol = RpcError::protocol(METHOD_NOT_FOUND, "no `secret/method`");
        assert_eq!(protocol.class(), "method_not_found");
        let store = rpc_error_from("get_pages", Error::Database("SELECT 1".into()));
        assert_eq!(store.class(), "database_error");
    }

    #[test]
    fn a_store_failure_never_leaks_its_query_text() {
        let leaky = Error::Database("SELECT ... WHERE pathname = '/secret'".to_string());
        let rpc = rpc_error_from("get_pages", leaky);
        assert_eq!(rpc.code, INTERNAL_ERROR);
        assert!(!rpc.message.contains("SELECT"));
        assert_eq!(rpc.data.as_ref().unwrap()["code"], "database_error");

        // A caller's own mistake is handed back verbatim, with the field named.
        let mine = Error::validation("range", "unknown range `7q`");
        let rpc = rpc_error_from("get_overview", mine);
        assert_eq!(rpc.code, INVALID_PARAMS);
        assert!(rpc.message.contains("7q"));
        assert_eq!(rpc.data.as_ref().unwrap()["field"], "range");
    }

    #[test]
    fn a_failed_response_omits_data_it_has_none_of() {
        let err = RpcError::protocol(METHOD_NOT_FOUND, "no such method");
        let body = rpc_fail(json!(3), &err);
        assert_eq!(body["jsonrpc"], "2.0");
        assert_eq!(body["id"], 3);
        assert_eq!(body["error"]["code"], METHOD_NOT_FOUND);
        assert!(body["error"].get("data").is_none());
    }

    #[test]
    fn metrics_default_rather_than_refuse() {
        let defaults = metrics_argument(&json!({})).unwrap();
        assert_eq!(defaults, vec![Metric::Visitors, Metric::Pageviews]);
        assert_eq!(
            metrics_argument(&json!({ "metrics": [] })).unwrap(),
            defaults
        );
        assert_eq!(
            metrics_argument(&json!({ "metrics": ["agent_fetches"] })).unwrap(),
            vec![Metric::AgentFetches]
        );
        assert!(metrics_argument(&json!({ "metrics": ["nonsense"] })).is_err());
        assert!(metrics_argument(&json!({ "metrics": [7] })).is_err());
    }
}

#[cfg(test)]
mod live {
    use axum::body::Body;
    use axum::http::Request;
    use micaforge_core::{crypto, new_id};
    use micaforge_store::models::keys;
    use serde_json::{json, Value};
    use uuid::Uuid;

    use super::mcp_session::{self, Join};
    use crate::routes::oauth::harness::Harness;

    /// A `stats:read` key on `org`, and its id.
    async fn key(h: &Harness, org: Uuid) -> (String, Uuid) {
        let token = format!("mfg_{}", crypto::random_token(32));
        let prefix: String = token.chars().take(16).collect();
        let id = new_id();
        keys::create(
            &h.st.pg,
            id,
            org,
            None,
            "agent",
            &prefix,
            &crypto::token_hash(&token),
            &json!(["stats:read"]),
            None,
        )
        .await
        .unwrap();
        (token, id)
    }

    fn request(method: &str, id: Option<u32>) -> Value {
        let mut body = json!({ "jsonrpc": "2.0", "method": method, "params": {} });
        if let Some(id) = id {
            body["id"] = json!(id);
        }
        if method == "initialize" {
            body["params"] = json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": { "name": "Directory check", "version": "1" } });
        }
        if method == "tools/call" {
            body["params"] = json!({ "name": "list_sites", "arguments": {} });
        }
        body
    }

    fn post(body: &Value, token: Option<&str>, session: Option<&str>) -> Request<Body> {
        let mut builder = Request::post("/api/mcp").header("content-type", "application/json");
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        if let Some(session) = session {
            builder = builder.header("mcp-session-id", session);
        }
        builder.body(Body::from(body.to_string())).unwrap()
    }

    /// The `field` array of `method`, asked without a credential.
    async fn open_list(h: &Harness, method: &str, field: &str) -> Vec<Value> {
        let (_, _, body) = h.send(post(&request(method, Some(10)), None, None)).await;
        body["result"][field]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// A request of the 2026-07-28 revision, with the headers it needs.
    fn modern(method: &str, mut params: Value, token: Option<&str>) -> Request<Body> {
        let name = params["name"].as_str().map(str::to_string);
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": "Modern", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": {}
        });
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let mut request = post(&body, token, None);
        let headers = request.headers_mut();
        headers.insert("mcp-protocol-version", "2026-07-28".parse().unwrap());
        headers.insert("mcp-method", method.parse().unwrap());
        if let Some(name) = name {
            headers.insert("mcp-name", name.parse().unwrap());
        }
        request
    }

    #[tokio::test]
    #[ignore = "needs Postgres and Valkey"]
    async fn a_client_of_the_stateless_revision_needs_no_session() {
        let h = Harness::new().await;
        let ada = h.person("ada@example.com").await;
        let (token, _) = key(&h, ada.org).await;

        // It may ask what the server is and list the tools without a credential.
        let (status, headers, body) = h.send(modern("server/discover", json!({}), None)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["result"]["supportedVersions"], json!(["2026-07-28"]));
        assert_eq!(body["result"]["resultType"], "complete");
        assert!(headers.get("mcp-session-id").is_none());
        let (status, _, body) = h.send(modern("tools/list", json!({}), None)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["result"]["cacheScope"], "public");

        // A call needs one, and is answered without `initialize`.
        let call = json!({ "name": "list_sites", "arguments": {} });
        let (status, headers, _) = h.send(modern("tools/call", call.clone(), None)).await;
        assert_eq!(status, 401);
        assert!(headers.get("www-authenticate").is_some());
        let (status, _, body) = h.send(modern("tools/call", call, Some(&token))).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["result"]["isError"], false);
        assert_eq!(body["result"]["resultType"], "complete");

        // A wrong argument is refused by name, a wrong method and revision by status.
        let wrong = json!({ "name": "get_pages", "arguments": { "site": 1, "top_k": 5 } });
        let (_, _, body) = h.send(modern("tools/call", wrong, Some(&token))).await;
        assert_eq!(body["result"]["isError"], true);
        assert_eq!(
            body["result"]["_meta"]["micaforge.com/error"]["field"],
            "top_k"
        );
        let (status, _, body) = h
            .send(modern("logging/setLevel", json!({}), Some(&token)))
            .await;
        assert_eq!((status, &body["error"]["code"]), (404, &json!(-32601)));
        let mut old = post(&request("tools/list", Some(1)), Some(&token), None);
        old.headers_mut()
            .insert("mcp-protocol-version", "1999-01-01".parse().unwrap());
        let (status, _, body) = h.send(old).await;
        assert_eq!((status, &body["error"]["code"]), (400, &json!(-32022)));

        h.finish().await;
    }

    #[tokio::test]
    #[ignore = "needs Postgres and Valkey"]
    async fn a_wrong_address_or_method_says_what_to_call() {
        let h = Harness::new().await;
        let get = |path: &str| Request::get(path).body(Body::empty()).unwrap();
        let (status, _, body) = h.send(get("/api/stats/visitor")).await;
        assert_eq!((status, &body["error"]["code"]), (404, &json!("not_found")));
        let text = body["error"]["message"].as_str().unwrap();
        assert!(text.contains("/api/stats/visitors"), "{text}");

        let (status, headers, body) = h.send(get("/api/mcp")).await;
        assert_eq!(status, 405, "{body}");
        assert_eq!(body["error"]["code"], "method_not_allowed");
        assert!(headers["allow"].to_str().unwrap().contains("POST"));

        // The `405` stays inside CORS: a browser asks with `OPTIONS` before
        // each write of a dashboard on another origin.
        let origin = h.st.cfg.dashboard_url.clone();
        for path in ["/api/auth/code", "/api/sites", "/api/imports"] {
            let preflight = Request::options(path)
                .header("origin", &origin)
                .header("access-control-request-method", "POST")
                .header("access-control-request-headers", "content-type")
                .body(Body::empty())
                .unwrap();
            let (status, headers, _) = h.send(preflight).await;
            assert_eq!(status, 200, "{path}");
            assert_eq!(
                headers["access-control-allow-origin"].to_str().unwrap(),
                origin
            );
        }

        let (status, _, body) = h.send(get("/api/stats/overview?site=1")).await;
        assert_eq!(status, 401);
        let text = body["error"]["message"].as_str().unwrap();
        assert!(text.contains("Authorization: Bearer mfg_"), "{text}");

        h.finish().await;
    }

    #[tokio::test]
    #[ignore = "needs Postgres and Valkey"]
    async fn a_client_lists_the_tools_before_it_signs_in() {
        let h = Harness::new().await;
        let ada = h.person("ada@example.com").await;
        let bob = h.person("bob@example.com").await;
        let (ada_key, ada_id) = key(&h, ada.org).await;
        let (bob_key, bob_id) = key(&h, bob.org).await;
        let ada_holder = format!("key:{ada_id}");
        let bob_holder = format!("key:{bob_id}");

        // The challenge every refused request gets, as before.
        let refused = |status: u16, headers: &axum::http::HeaderMap, body: &Value| {
            assert_eq!(status, 401, "{body}");
            assert_eq!(body["error"]["code"], "unauthorized");
            assert_eq!(
                headers.get("www-authenticate").unwrap().to_str().unwrap(),
                crate::routes::oauth::www_authenticate(&h.st)
            );
        };

        // Connect without a credential.
        let (status, headers, body) = h
            .send(post(&request("initialize", Some(1)), None, None))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            body["result"]["serverInfo"]["websiteUrl"],
            "https://micaforge.com"
        );
        let session = headers["mcp-session-id"].to_str().unwrap().to_string();
        let initialized = request("notifications/initialized", None);
        let (status, _, _) = h.send(post(&initialized, None, Some(&session))).await;
        assert_eq!(status, 202);
        let (status, _, body) = h
            .send(post(&request("ping", Some(2)), None, Some(&session)))
            .await;
        assert_eq!((status, &body["result"]), (200, &json!({})));

        // The whole list, the same as a key gets.
        let list = request("tools/list", Some(3));
        let (status, _, open) = h.send(post(&list, None, Some(&session))).await;
        assert_eq!(status, 200, "{open}");
        let (_, _, keyed) = h.send(post(&list, Some(&bob_key), None)).await;
        assert_eq!(open["result"], keyed["result"]);
        assert_eq!(
            open["result"]["tools"].as_array().unwrap().len(),
            super::tool_definitions().len()
        );

        // The prompts and resources are fixed catalogues: the full lists.
        for method in ["prompts/list", "resources/list", "resources/templates/list"] {
            let (status, _, open) = h
                .send(post(&request(method, Some(9)), None, Some(&session)))
                .await;
            assert_eq!(status, 200, "{method}: {open}");
            let (_, _, keyed) = h
                .send(post(&request(method, Some(9)), Some(&bob_key), None))
                .await;
            assert_eq!(open["result"], keyed["result"], "{method}");
        }
        assert!(!open_list(&h, "prompts/list", "prompts").await.is_empty());
        assert!(!open_list(&h, "resources/list", "resources")
            .await
            .is_empty());

        // Everything else stays behind the challenge.
        for method in [
            "tools/call",
            "prompts/get",
            "resources/read",
            "completion/complete",
        ] {
            let (status, headers, body) = h
                .send(post(&request(method, Some(4)), None, Some(&session)))
                .await;
            refused(status, &headers, &body);
        }
        let batch = json!([
            request("tools/list", Some(5)),
            request("tools/call", Some(6))
        ]);
        let (status, headers, body) = h.send(post(&batch, None, None)).await;
        refused(status, &headers, &body);
        let malformed = Request::post("/api/mcp").body(Body::from("{")).unwrap();
        let (status, headers, body) = h.send(malformed).await;
        refused(status, &headers, &body);
        let (status, headers, body) = h.send(post(&list, Some("mfg_not_a_real_key"), None)).await;
        refused(status, &headers, &body);
        let delete = Request::delete("/api/mcp")
            .header("mcp-session-id", &session)
            .body(Body::empty())
            .unwrap();
        let (status, headers, body) = h.send(delete).await;
        refused(status, &headers, &body);

        // The first key that uses the session gets it, and keeps it.
        let call = request("tools/call", Some(7));
        let (status, _, body) = h.send(post(&call, Some(&ada_key), Some(&session))).await;
        assert_eq!(status, 200, "{body}");
        assert!(body["result"]["isError"] != true, "{body}");
        assert!(matches!(
            mcp_session::join(&h.st, &session, Some(&ada_holder)).await,
            Join::Joined(facts) if facts.name == "Directory check"
        ));
        // Nobody else can use it: another key reads it as unknown, no
        // credential gets the challenge, and another key cannot end it.
        assert_eq!(
            mcp_session::join(&h.st, &session, Some(&bob_holder)).await,
            Join::Unknown
        );
        let (status, headers, body) = h.send(post(&list, None, Some(&session))).await;
        refused(status, &headers, &body);
        let delete = |token: &str| {
            Request::delete("/api/mcp")
                .header("authorization", format!("Bearer {token}"))
                .header("mcp-session-id", &session)
                .body(Body::empty())
                .unwrap()
        };
        let (status, _, _) = h.send(delete(&bob_key)).await;
        assert_eq!(status, 204);
        assert!(matches!(
            mcp_session::join(&h.st, &session, Some(&ada_holder)).await,
            Join::Joined(_)
        ));
        let (status, _, _) = h.send(delete(&ada_key)).await;
        assert_eq!(status, 204);
        assert_eq!(
            mcp_session::join(&h.st, &session, Some(&ada_holder)).await,
            Join::Unknown
        );

        // A session opened with a key is that key's from the start.
        let (_, headers, _) = h
            .send(post(&request("initialize", Some(8)), Some(&bob_key), None))
            .await;
        let bobs = headers["mcp-session-id"].to_str().unwrap().to_string();
        assert_eq!(
            mcp_session::join(&h.st, &bobs, Some(&ada_holder)).await,
            Join::Unknown
        );
        let (status, headers, body) = h.send(post(&list, None, Some(&bobs))).await;
        refused(status, &headers, &body);

        h.finish().await;
    }
}
