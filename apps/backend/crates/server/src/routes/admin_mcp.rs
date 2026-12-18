//! `POST /api/admin/mcp` — the instance operator's MCP server, and
//! `GET /api/admin/sites/{site}/ingest-key`, its one REST companion.
//!
//! The tenant MCP at `/api/mcp` reads analytics inside one organisation's
//! grant. This one manages: it creates, edits and deletes sites in any
//! organisation the operator's account belongs to, and hands an agent what a
//! new product needs to start sending data. `docs/CONTRACT.md` §12.
//!
//! ## The credential
//!
//! An operator key ([`crate::extract::authenticate_operator`]): an ordinary
//! `mfg_` row in `api_keys` with the `operator` scope, inserted by the
//! operator, acting as its organisation's owner with that person's full
//! roles. Anything else, and no credential at all, is `401` or `403` before a
//! byte of the body is read. There is no open `tools/list` here: the
//! catalogue describes the admin surface, and nobody without the key needs it.
//!
//! ## No secret in a tool result
//!
//! A tool result lands in a model's context, and a context is logged, cached
//! and summarised in places nobody audits. So the ingest key leaves the server
//! only through `GET /api/admin/sites/{site}/ingest-key`, as plain text, for a
//! shell pipeline to carry straight to where it is used. The tools name the
//! key by its prefix and a fingerprint, which is enough to tell which key a
//! deployment holds and is worthless to forge a signature with.
//!
//! ## Audit
//!
//! Every `tools/call` writes one `admin.tool_called` row (tool, arguments,
//! outcome) to the key's organisation, after the call, and every key read
//! writes `admin.ingest_key_read`. The changes a tool makes also write their
//! usual rows (`site.created`, ...) through the same functions the dashboard
//! uses, so the log reads the same whoever made the change.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use micaforge_core::{crypto, Audience, Error, Result};
use micaforge_query::stats;
use micaforge_store::models::orgs;
use micaforge_store::models::sites::{self, Site};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::mcp::{
    accepted, envelope_from_args, header_text, json_response, negotiate, rpc_error_from, rpc_fail,
    rpc_ok, string_argument, RpcError, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND,
    PARSE_ERROR, SUPPORTED_VERSIONS,
};
use super::mcp_shape;
use super::orgs::{require_at_least, ADMIN, OWNER, VIEWER};
use super::sites as site_routes;
use crate::audit::{self, Entry};
use crate::error::ApiError;
use crate::extract::{authenticate_operator, Operator};
use crate::state::AppState;

/// The organisation `create_site` uses when the call names none.
const DEFAULT_ORG: &str = "Websites";

/// Pages `get_site_stats` lists when the call does not say.
const DEFAULT_TOP_PAGES: u64 = 10;

/// Most pages `get_site_stats` lists.
const MAX_TOP_PAGES: u64 = 100;

/// Characters of the ingest key shown in the clear: `mfi_` and four more.
const KEY_PREFIX_SHOWN: usize = 8;

/// Argument names whose values are never written to the audit log. No tool
/// takes a secret today; this keeps it so if one ever does.
const SECRET_ARGUMENTS: &[&str] = &["key", "token", "secret", "password", "ingest_key"];

/// The admin MCP endpoint and the ingest-key read.
///
/// Absolute paths, merged at the root. Neither uses the `AuthUser`
/// extractor: `extract::key_route_policy` refuses every key under
/// `/api/admin`, and these two take only an operator key, checked here.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/mcp", post(handle))
        .route("/api/admin/sites/{site}/ingest-key", get(read_ingest_key))
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

/// JSON-RPC 2.0 over one HTTP POST, the Streamable HTTP transport without
/// server-sent streams, as `/api/mcp` speaks it.
async fn handle(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Response, ApiError> {
    let op = authenticate_operator(&st, &headers).await?;

    if let Some(version) = header_text(&headers, "mcp-protocol-version") {
        if !SUPPORTED_VERSIONS.contains(&version.as_str()) {
            let err = RpcError::protocol(
                INVALID_REQUEST,
                format!(
                    "MCP-Protocol-Version `{version}` is not one this server speaks: {}",
                    SUPPORTED_VERSIONS.join(", ")
                ),
            );
            let mut response = json_response(rpc_fail(Value::Null, &err));
            *response.status_mut() = StatusCode::BAD_REQUEST;
            return Ok(response);
        }
    }

    let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
        let err = RpcError::protocol(PARSE_ERROR, "the request body is not valid JSON");
        return Ok(json_response(rpc_fail(Value::Null, &err)));
    };

    Ok(match payload {
        Value::Array(items) if !items.is_empty() => {
            let mut replies = Vec::with_capacity(items.len());
            for item in &items {
                if let Some(reply) = dispatch(&st, &op, item).await {
                    replies.push(reply);
                }
            }
            if replies.is_empty() {
                accepted()
            } else {
                json_response(Value::Array(replies))
            }
        }
        item @ Value::Object(_) => match dispatch(&st, &op, &item).await {
            Some(reply) => json_response(reply),
            None => accepted(),
        },
        _ => {
            let err = RpcError::protocol(
                INVALID_REQUEST,
                "a JSON-RPC request is an object, or a non-empty array of objects",
            );
            json_response(rpc_fail(Value::Null, &err))
        }
    })
}

/// Answer one request, or `None` for a notification.
async fn dispatch(st: &AppState, op: &Operator, item: &Value) -> Option<Value> {
    let id = item.get("id")?.clone();
    if item.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        let err = RpcError::protocol(INVALID_REQUEST, "`jsonrpc` must be exactly \"2.0\"");
        return Some(rpc_fail(id, &err));
    }
    let Some(method) = item.get("method").and_then(Value::as_str) else {
        let err = RpcError::protocol(INVALID_REQUEST, "a request needs a `method`");
        return Some(rpc_fail(id, &err));
    };
    let params = item.get("params").cloned().unwrap_or(Value::Null);

    let outcome = match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => call_tool(st, op, &params).await,
        other => Err(RpcError::protocol(
            METHOD_NOT_FOUND,
            format!("`{other}` is not a method this server implements"),
        )),
    };
    Some(match outcome {
        Ok(result) => rpc_ok(id, result),
        Err(error) => rpc_fail(id, &error),
    })
}

/// What the server tells a client on connection.
fn initialize_result(params: &Value) -> Value {
    json!({
        "protocolVersion": negotiate(params.get("protocolVersion").and_then(Value::as_str)),
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "micaforge-admin",
            "title": "Micaforge admin",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": INSTRUCTIONS,
    })
}

/// The server instructions, for an agent that has never seen Micaforge.
const INSTRUCTIONS: &str = "Micaforge is cookieless web analytics that also counts AI agents \
and crawlers. This is its admin server: it manages the sites of the operator's own account. \
A site is one tracked domain. It has a numeric site id (used in the tracking snippet and by \
every tool here), a UUID, and belongs to one organisation; the operator's product sites live \
in the organisation \"Websites\". To add analytics to a new product: call create_site with the \
domain. Its answer has everything the product needs: the site id, the browser snippet, the \
Astro and Cloudflare Workers setup, and the server-side ingest endpoint with its signature \
scheme. Browser tracking needs only the snippet. Server-side tracking of AI agents and crawlers \
(which never run JavaScript) needs the site's ingest key, a secret. No tool returns it: tools \
show only its prefix and fingerprint. Move it with the shell pipeline in \
get_tracking_setup.ingest_key.fetch, straight into the product's secret store, never into this \
conversation. Check that data arrives with get_site_stats. delete_site needs confirm set to the \
site's domain and cannot be undone. rotate_ingest_key stops the old key at once, so update every \
deployment that holds it. Every call is written to the audit log.";

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

/// The `site` argument's schema: three ways to name one site.
fn site_schema() -> Value {
    json!({
        "type": ["integer", "string"],
        "description": "The site: its numeric site id (e.g. 51), its UUID, or its domain (e.g. \"gitdebt.com\")."
    })
}

/// A write tool's hints.
fn write_hints(destructive: bool, idempotent: bool) -> Value {
    json!({
        "readOnlyHint": false,
        "destructiveHint": destructive,
        "idempotentHint": idempotent,
        "openWorldHint": false
    })
}

/// The tool catalogue.
fn tools() -> Vec<Value> {
    let range_props = json!({
        "range": { "type": "string", "description": "A named window: today, yesterday, 24h, 7d, 30d, 90d, 12mo, mtd, ytd, all. Default 7d." },
        "start": { "type": "string", "description": "Start date YYYY-MM-DD, in the site's timezone. Use with end instead of range." },
        "end": { "type": "string", "description": "End date YYYY-MM-DD, inclusive." },
        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_TOP_PAGES, "description": "Top pages to list. Default 10." }
    });
    let mut stats_props = Map::new();
    stats_props.insert("site".into(), site_schema());
    if let Value::Object(more) = range_props {
        stats_props.extend(more);
    }
    let stats_schema = json!({
        "type": "object",
        "properties": Value::Object(stats_props),
        "required": ["site"],
        "additionalProperties": false
    });

    vec![
        json!({
            "name": "whoami",
            "description": "Who this server acts as, and a count of what it manages: the account, the operator key's name and prefix, the number of organisations and sites, and the API and dashboard addresses. Call it first to check the connection.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "list_orgs",
            "description": "List the organisations of the operator's account, with the account's role and the number of sites in each. Sites are always created in an organisation; product sites go in \"Websites\".",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "list_sites",
            "description": "List the sites the operator's account can reach, oldest first: numeric site id, UUID, domain, name, organisation, timezone, creation time. Pass org to list one organisation.",
            "inputSchema": {
                "type": "object",
                "properties": { "org": { "type": "string", "description": "Organisation name, slug or UUID." } },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_site",
            "description": "One site's settings, its organisation, and the account's role on it.",
            "inputSchema": { "type": "object", "properties": { "site": site_schema() }, "required": ["site"], "additionalProperties": false }
        }),
        json!({
            "name": "create_site",
            "description": "Create a site for a domain and return its full tracking setup (the same answer as get_tracking_setup). One site per hostname: www.example.com and example.com are different sites, so use the hostname the product serves. Fails with a conflict when the domain is already tracked; call list_sites to find it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "domain": { "type": "string", "description": "Hostname, e.g. \"example.com\". A scheme or path is stripped." },
                    "name": { "type": "string", "description": "Display name. Default: the domain." },
                    "org": { "type": "string", "description": "Organisation name, slug or UUID. Default \"Websites\"." },
                    "timezone": { "type": "string", "description": "IANA timezone the reports are cut in. Default UTC." }
                },
                "required": ["domain"],
                "additionalProperties": false
            },
            "annotations": write_hints(false, false)
        }),
        json!({
            "name": "update_site",
            "description": "Change a site's name, domain, timezone or public flag. Absent fields stay as they are. A public site's dashboard can be read by anyone with its share address.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "site": site_schema(),
                    "name": { "type": "string" },
                    "domain": { "type": "string" },
                    "timezone": { "type": "string", "description": "IANA timezone." },
                    "public": { "type": "boolean" }
                },
                "required": ["site"],
                "additionalProperties": false
            },
            "annotations": write_hints(false, true)
        }),
        json!({
            "name": "delete_site",
            "description": "Delete a site and its settings, goals, keys and share links. Its event rows are removed later by the retention job. Cannot be undone. confirm must be the site's exact domain.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "site": site_schema(),
                    "confirm": { "type": "string", "description": "The site's domain, typed out, to confirm the deletion." }
                },
                "required": ["site", "confirm"],
                "additionalProperties": false
            },
            "annotations": write_hints(true, true)
        }),
        json!({
            "name": "get_tracking_setup",
            "description": "Everything a product needs to send data to a site: the browser snippet, how to add it to an Astro site on Cloudflare Workers (and its CSP), and the server-side ingest endpoint for AI-agent and crawler hits with its HMAC signature scheme. The ingest key appears only as prefix and fingerprint, with the shell command that moves the real value into a secret store without showing it. Mints the key if the site has none.",
            "inputSchema": { "type": "object", "properties": { "site": site_schema() }, "required": ["site"], "additionalProperties": false }
        }),
        json!({
            "name": "rotate_ingest_key",
            "description": "Replace a site's ingest key. The old key stops verifying at once, so every server that signs with it fails until it gets the new one (use the fetch pipeline in the answer). Returns the new key's prefix and fingerprint, never the key.",
            "inputSchema": { "type": "object", "properties": { "site": site_schema() }, "required": ["site"], "additionalProperties": false },
            "annotations": write_hints(true, false)
        }),
        json!({
            "name": "get_site_stats",
            "description": "A short read to check that tracking works: visitors, sessions and pageviews of people, fetches and distinct agents of AI agents and crawlers, and the top pages, over a window (default the last 7 days). Data shows within seconds of the first hit.",
            "inputSchema": stats_schema
        }),
    ]
    .into_iter()
    .map(mcp_shape::finish_tool)
    .collect()
}

/// Run a tool and wrap the answer, then audit the call.
async fn call_tool(
    st: &AppState,
    op: &Operator,
    params: &Value,
) -> std::result::Result<Value, RpcError> {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err(RpcError::protocol(
            INVALID_PARAMS,
            "`tools/call` needs the tool's `name`",
        ));
    };
    if !tools().iter().any(|t| t["name"] == name) {
        return Err(RpcError {
            code: INVALID_PARAMS,
            message: format!("unknown tool `{name}`; call `tools/list` for the tools"),
            data: Some(json!({ "code": "unknown_tool", "tool": name })),
        });
    }
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(args @ Value::Object(_)) => args.clone(),
        Some(_) => {
            return Err(RpcError::protocol(
                INVALID_PARAMS,
                "`arguments` must be an object",
            ))
        }
    };

    let outcome = run_tool(st, op, name, &args).await;
    let error_code = outcome.as_ref().err().map(|e| e.code());
    audit::record(
        st,
        &op.auth,
        Entry::new("admin.tool_called")
            .org(op.org_id)
            .target("tool", name, name)
            .meta(json!({
                "arguments": redact(&args),
                "outcome": if error_code.is_some() { "error" } else { "ok" },
                "error": error_code,
            })),
    )
    .await;

    match outcome {
        Ok(payload) => Ok(mcp_shape::success(payload)),
        Err(e) => match mcp_shape::tool_error(&e) {
            Some(result) => Ok(result),
            None => Err(rpc_error_from(name, e)),
        },
    }
}

/// The arguments as the audit log keeps them: secret-named values replaced.
fn redact(args: &Value) -> Value {
    match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let secret = SECRET_ARGUMENTS.iter().any(|s| k.eq_ignore_ascii_case(s));
                    let v = if secret {
                        json!("[redacted]")
                    } else {
                        redact(v)
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        other => other.clone(),
    }
}

async fn run_tool(st: &AppState, op: &Operator, name: &str, args: &Value) -> Result<Value> {
    match name {
        "whoami" => whoami(st, op).await,
        "list_orgs" => list_orgs(st, op).await,
        "list_sites" => list_sites(st, op, string_argument(args, "org")).await,
        "get_site" => {
            let site = site_with_role(st, op, args, VIEWER).await?;
            site_view(st, op, &site).await
        }
        "create_site" => create_site(st, op, args).await,
        "update_site" => update_site(st, op, args).await,
        "delete_site" => delete_site(st, op, args).await,
        "get_tracking_setup" => {
            let site = site_with_role(st, op, args, ADMIN).await?;
            tracking(st, &site).await
        }
        "rotate_ingest_key" => {
            let site = site_with_role(st, op, args, ADMIN).await?;
            let key = site_routes::rotate_and_record(st, &op.auth, &site).await?;
            Ok(json!({
                "site_id": site.site_id_u16(),
                "domain": site.domain,
                "ingest_key": key_summary(st, &site, &key),
                "note": "the previous key stopped verifying immediately; move the new one with ingest_key.fetch",
            }))
        }
        "get_site_stats" => site_stats(st, op, args).await,
        other => Err(Error::validation(
            "name",
            format!("`{other}` is not a tool this server offers"),
        )),
    }
}

// ---------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------

/// How a call names a site.
#[derive(Debug, PartialEq, Eq)]
enum SiteRef {
    Number(u16),
    Id(Uuid),
    Domain(String),
}

/// Read the `site` argument.
fn site_ref(args: &Value) -> Result<SiteRef> {
    let bad = || {
        Error::validation(
            "site",
            "must be a numeric site id, a site UUID or a domain; call list_sites",
        )
    };
    match args.get("site") {
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
            .map(SiteRef::Number)
            .ok_or_else(bad),
        Some(Value::String(raw)) => {
            let raw = raw.trim();
            if let Ok(n) = raw.parse::<u16>() {
                return if n > 0 {
                    Ok(SiteRef::Number(n))
                } else {
                    Err(bad())
                };
            }
            if let Ok(id) = Uuid::parse_str(raw) {
                return Ok(SiteRef::Id(id));
            }
            site_routes::clean_domain(raw)
                .map(SiteRef::Domain)
                .map_err(|_| bad())
        }
        None => Err(Error::validation("site", "is required; call list_sites")),
        Some(_) => Err(bad()),
    }
}

/// Load the named site and require the account to hold `needed` on it. A
/// site the account cannot reach reads as missing.
async fn site_with_role(st: &AppState, op: &Operator, args: &Value, needed: &str) -> Result<Site> {
    let reference = site_ref(args)?;
    let missing = || Error::not_found("site; call list_sites for the sites this account reaches");
    let found = match &reference {
        SiteRef::Number(n) => sites::get_by_site_id(&st.pg, *n).await.ok(),
        SiteRef::Id(id) => sites::get(&st.pg, *id).await.ok(),
        SiteRef::Domain(domain) => sites::get_by_domain(&st.pg, domain).await?,
    };
    let site = found.ok_or_else(missing)?;
    let role = site_routes::effective_site_role(&st.pg, &site, op.auth.user.id)
        .await
        .map_err(|_| missing())?;
    require_at_least(&role, needed)?;
    Ok(site)
}

/// The account's organisations, oldest first.
async fn account_orgs(st: &AppState, op: &Operator) -> Result<Vec<orgs::Organization>> {
    orgs::list_for_user(&st.pg, op.auth.user.id).await
}

/// Find one of the account's organisations by name, slug or UUID.
fn pick_org<'a>(all: &'a [orgs::Organization], wanted: &str) -> Result<&'a orgs::Organization> {
    let wanted = wanted.trim();
    let id = Uuid::parse_str(wanted).ok();
    all.iter()
        .find(|o| Some(o.id) == id)
        .or_else(|| all.iter().find(|o| o.slug == wanted))
        .or_else(|| all.iter().find(|o| o.name.eq_ignore_ascii_case(wanted)))
        .ok_or_else(|| {
            let names: Vec<&str> = all.iter().map(|o| o.name.as_str()).collect();
            Error::validation(
                "org",
                format!(
                    "no organisation `{wanted}`; this account has: {}",
                    names.join(", ")
                ),
            )
        })
}

// ---------------------------------------------------------------------------
// Tool bodies
// ---------------------------------------------------------------------------

async fn whoami(st: &AppState, op: &Operator) -> Result<Value> {
    let orgs = account_orgs(st, op).await?;
    let sites = sites::list_sites_for_user(&st.pg, op.auth.user.id).await?;
    Ok(json!({
        "account": op.auth.user.email,
        "operator_key": { "name": op.key_name, "prefix": op.key_prefix },
        "organisations": orgs.len(),
        "sites": sites.len(),
        "default_org": DEFAULT_ORG,
        "api": st.cfg.public_url.trim_end_matches('/'),
        "dashboard": st.cfg.dashboard_url.trim_end_matches('/'),
    }))
}

async fn list_orgs(st: &AppState, op: &Operator) -> Result<Value> {
    let mut out = Vec::new();
    for org in account_orgs(st, op).await? {
        let role = orgs::get_member(&st.pg, org.id, op.auth.user.id)
            .await?
            .map(|m| m.role);
        let count = sites::list_for_org(&st.pg, org.id).await?.len();
        out.push(json!({
            "id": org.id,
            "name": org.name,
            "slug": org.slug,
            "role": role,
            "sites": count,
            "created_at": org.created_at,
        }));
    }
    Ok(Value::Array(out))
}

async fn list_sites(st: &AppState, op: &Operator, org: Option<&str>) -> Result<Value> {
    let orgs = account_orgs(st, op).await?;
    let only = match org {
        Some(wanted) => Some(pick_org(&orgs, wanted)?.id),
        None => None,
    };
    let rows = sites::list_sites_for_user(&st.pg, op.auth.user.id)
        .await?
        .into_iter()
        .filter(|s| only.is_none_or(|id| s.org_id == id))
        .map(|s| {
            let org_name = orgs
                .iter()
                .find(|o| o.id == s.org_id)
                .map(|o| o.name.clone());
            json!({
                "site_id": s.site_id_u16(),
                "id": s.id,
                "domain": s.domain,
                "name": s.name,
                "org": org_name,
                "org_id": s.org_id,
                "timezone": s.timezone,
                "public": s.public,
                "created_at": s.created_at,
            })
        })
        .collect();
    Ok(Value::Array(rows))
}

/// One site as `get_site` and the writes answer it.
async fn site_view(st: &AppState, op: &Operator, site: &Site) -> Result<Value> {
    let role = site_routes::effective_site_role(&st.pg, site, op.auth.user.id).await?;
    let mut out = site_routes::site_json(site, Some(&role));
    let org = orgs::get(&st.pg, site.org_id).await?;
    out["org"] = json!(org.name);
    Ok(out)
}

async fn create_site(st: &AppState, op: &Operator, args: &Value) -> Result<Value> {
    let domain = string_argument(args, "domain")
        .ok_or_else(|| Error::validation("domain", "is required, e.g. \"example.com\""))?;
    let orgs = account_orgs(st, op).await?;
    let org = pick_org(&orgs, string_argument(args, "org").unwrap_or(DEFAULT_ORG))?;
    let site = site_routes::add_site(
        st,
        &op.auth,
        org.id,
        domain,
        string_argument(args, "name"),
        string_argument(args, "timezone"),
    )
    .await?;
    let mut out = tracking(st, &site).await?;
    out["created"] = json!(true);
    out["id"] = json!(site.id);
    out["name"] = json!(site.name);
    out["org"] = json!(org.name);
    Ok(out)
}

async fn update_site(st: &AppState, op: &Operator, args: &Value) -> Result<Value> {
    let site = site_with_role(st, op, args, ADMIN).await?;
    let patch = site_routes::SitePatch {
        name: string_argument(args, "name").map(str::to_string),
        domain: string_argument(args, "domain").map(str::to_string),
        timezone: string_argument(args, "timezone").map(str::to_string),
        public: args.get("public").and_then(Value::as_bool),
        settings: None,
    };
    let updated = site_routes::edit_site(st, &op.auth, &site, patch).await?;
    site_view(st, op, &updated).await
}

async fn delete_site(st: &AppState, op: &Operator, args: &Value) -> Result<Value> {
    let site = site_with_role(st, op, args, OWNER).await?;
    confirm_matches(&site, string_argument(args, "confirm"))?;
    site_routes::remove_site(st, &op.auth, &site).await?;
    let mut out = site_routes::deleted_json(&site);
    out["domain"] = json!(site.domain);
    Ok(out)
}

/// A deletion goes ahead only when `confirm` is the site's domain.
fn confirm_matches(site: &Site, confirm: Option<&str>) -> Result<()> {
    match confirm {
        Some(typed) if typed.trim().eq_ignore_ascii_case(&site.domain) => Ok(()),
        _ => Err(Error::validation(
            "confirm",
            format!(
                "must be the site's domain, `{}`, to delete it; nothing was deleted",
                site.domain
            ),
        )),
    }
}

/// The full tracking setup of a site. Mints the ingest key when absent, so
/// the fetch command it names works at once.
async fn tracking(st: &AppState, site: &Site) -> Result<Value> {
    let key = site_routes::ingest_key(&st.pg, &st.cfg, site).await?;
    let mut out = site_routes::tracking_setup(st, site).await?;
    let base = st.cfg.public_url.trim_end_matches('/');
    let numeric = site.site_id_u16();

    out["astro"] = json!({
        "snippet": format!(
            "<script is:inline defer data-site=\"{numeric}\" src=\"{base}/mf.js\"></script>"
        ),
        "where": "In the <head> of the base layout (for example src/layouts/BaseLayout.astro or the shared head component). is:inline keeps Astro from bundling it, so it loads from Micaforge and stays cached across sites.",
        "csp": format!("If the site sends a Content-Security-Policy, add {base} to script-src and connect-src."),
        "cloudflare_workers": "Nothing else is needed for browser tracking: the snippet runs in the visitor's browser, whatever serves the HTML.",
    });
    out["server_side"] = json!({
        "purpose": "AI agents and crawlers never run the snippet. To count them, the server (or Worker) that answers them reports each such request to the edge endpoint.",
        "endpoint": format!("POST {base}/api/log/edge"),
        "content_type": "application/json",
        "body": format!(
            "{{\"site_id\":{numeric},\"agent_events\":[{{\"timestamp\":\"<RFC 3339>\",\"user_agent\":\"...\",\"method\":\"GET\",\"hostname\":\"{}\",\"pathname\":\"/\",\"querystring\":\"\",\"status\":200,\"duration_ms\":12,\"content_type\":\"text/html\",\"ip\":\"<client ip>\"}}],\"events\":[]}}",
            site.domain
        ),
        "signature": "Header x-micaforge-signature: t=<unix seconds>,v1=<hex HMAC-SHA256 of \"<t>.<raw body bytes>\" keyed with the ingest key>. t must be within 300 s of the server clock; an exact repeat is refused with 409. 202 means accepted.",
        "cloudflare_workers": "Send from ctx.waitUntil(...) so the response is not delayed, and read the key from a Worker secret: MICAFORGE_INGEST_KEY. The npm package @micaforge/sdk-server (Hono middleware: @micaforge/sdk-server/hono) signs and batches for you on Workers.",
        "secret_name": "MICAFORGE_INGEST_KEY",
    });
    out["ingest_key"] = key_summary(st, site, &key);
    Ok(out)
}

/// The ingest key as a tool may show it: prefix, fingerprint, and how to move
/// the value without reading it.
fn key_summary(st: &AppState, site: &Site, key: &str) -> Value {
    let url = format!(
        "{}/api/admin/sites/{}/ingest-key",
        st.cfg.public_url.trim_end_matches('/'),
        site.site_id_u16()
    );
    let fetch = format!(
        "acct micaforge-admin sh -c 'curl -sf -H \"Authorization: Bearer $MICAFORGE_ADMIN_TOKEN\" {url}'"
    );
    json!({
        "prefix": key_prefix(key),
        "fingerprint": key_fingerprint(key),
        "fetch_url": url,
        "fetch": fetch,
        "examples": {
            "wrangler_secret": format!("{fetch} | npx wrangler secret put MICAFORGE_INGEST_KEY"),
            "acct_file": format!("{fetch} | acct set <name> MICAFORGE_INGEST_KEY"),
            "check_length_only": format!("{fetch} | wc -c"),
        },
        "note": "The fetch command prints the bare key on stdout with no newline. Pipe it into its destination; never print it.",
    })
}

/// The leading characters of a key, safe to show.
fn key_prefix(key: &str) -> String {
    key.chars().take(KEY_PREFIX_SHOWN).collect()
}

/// A stable short identifier of a key: the first 12 hex digits of its SHA-256.
fn key_fingerprint(key: &str) -> String {
    crypto::token_hash(key).chars().take(12).collect()
}

async fn site_stats(st: &AppState, op: &Operator, args: &Value) -> Result<Value> {
    let site = site_with_role(st, op, args, VIEWER).await?;
    let mut query = args.clone();
    if string_argument(args, "range").is_none() && string_argument(args, "start").is_none() {
        query["range"] = json!("7d");
    }
    query["limit"] = json!(args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TOP_PAGES)
        .clamp(1, MAX_TOP_PAGES));
    let env = envelope_from_args(&site, &query)?;

    let humans = stats::overview(&st.ch, &env).await?;
    let mut agent_env = env.clone();
    agent_env.audience = Audience::Agent;
    let agents = stats::overview(&st.ch, &agent_env).await?;
    let pages = stats::pages(&st.ch, &env).await?;

    Ok(json!({
        "site_id": site.site_id_u16(),
        "domain": site.domain,
        "from": env.range.start,
        "to": env.range.end,
        "timezone": env.range.tz.name(),
        "people": {
            "visitors": humans.visitors,
            "sessions": humans.sessions,
            "pageviews": humans.pageviews,
        },
        "agents": {
            "distinct_agents": agents.visitors,
            "fetches": agents.pageviews,
        },
        "top_pages": pages.iter().map(|p| json!({
            "path": p.path,
            "pageviews": p.pageviews,
            "visitors": p.visitors,
        })).collect::<Vec<_>>(),
        "tracking_works": humans.pageviews > 0 || agents.pageviews > 0,
    }))
}

// ---------------------------------------------------------------------------
// REST: the ingest key
// ---------------------------------------------------------------------------

/// `GET /api/admin/sites/{site}/ingest-key` — the bare key, for a pipeline.
///
/// Plain text with no newline, so `| wrangler secret put` stores exactly the
/// key. Never cached. `admin` on the site, the floor the dashboard's tracking
/// screen sets for the same value.
async fn read_ingest_key(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(site): Path<String>,
) -> std::result::Result<Response, ApiError> {
    let op = authenticate_operator(&st, &headers).await?;
    let site = site_with_role(&st, &op, &json!({ "site": site }), ADMIN).await?;
    let key = site_routes::ingest_key(&st.pg, &st.cfg, &site).await?;
    audit::record(
        &st,
        &op.auth,
        Entry::new("admin.ingest_key_read")
            .site(&site)
            .meta(json!({ "fingerprint": key_fingerprint(&key) })),
    )
    .await;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        key,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn site(domain: &str) -> Site {
        Site {
            id: Uuid::from_u128(7),
            site_id: 51,
            org_id: Uuid::from_u128(1),
            domain: domain.into(),
            name: "Example".into(),
            timezone: "UTC".into(),
            public: false,
            settings: json!({}),
            salt_rotated_at: None,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn every_tool_is_described_and_every_write_says_so() {
        let tools = tools();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        for wanted in [
            "whoami",
            "list_orgs",
            "list_sites",
            "get_site",
            "create_site",
            "update_site",
            "delete_site",
            "get_tracking_setup",
            "rotate_ingest_key",
            "get_site_stats",
        ] {
            assert!(names.contains(&wanted), "{wanted} is missing");
        }
        for tool in &tools {
            assert!(tool["description"].as_str().is_some_and(|d| d.len() > 40));
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert!(tool["title"].is_string());
        }
        let read_only = |name: &str| {
            tools.iter().find(|t| t["name"] == name).unwrap()["annotations"]["readOnlyHint"]
                .as_bool()
                .unwrap()
        };
        for write in [
            "create_site",
            "update_site",
            "delete_site",
            "rotate_ingest_key",
        ] {
            assert!(!read_only(write), "{write} must not claim to be a read");
        }
        assert!(read_only("get_site_stats"));
        let delete = tools.iter().find(|t| t["name"] == "delete_site").unwrap();
        assert_eq!(delete["annotations"]["destructiveHint"], true);
        assert!(delete["inputSchema"]["required"]
            .as_array()
            .unwrap()
            .contains(&json!("confirm")));
    }

    #[test]
    fn a_site_can_be_named_three_ways() {
        assert_eq!(
            site_ref(&json!({ "site": 51 })).unwrap(),
            SiteRef::Number(51)
        );
        assert_eq!(
            site_ref(&json!({ "site": "51" })).unwrap(),
            SiteRef::Number(51)
        );
        let id = Uuid::from_u128(9);
        assert_eq!(
            site_ref(&json!({ "site": id.to_string() })).unwrap(),
            SiteRef::Id(id)
        );
        assert_eq!(
            site_ref(&json!({ "site": "https://GitDebt.com/" })).unwrap(),
            SiteRef::Domain("gitdebt.com".into())
        );
        assert!(site_ref(&json!({ "site": 0 })).is_err());
        assert!(site_ref(&json!({ "site": 70000 })).is_err());
        assert!(site_ref(&json!({})).is_err());
        assert!(site_ref(&json!({ "site": true })).is_err());
    }

    #[test]
    fn a_deletion_needs_the_domain_typed_out() {
        let s = site("example.com");
        assert!(confirm_matches(&s, Some("example.com")).is_ok());
        assert!(confirm_matches(&s, Some(" Example.com ")).is_ok());
        assert!(confirm_matches(&s, Some("yes")).is_err());
        assert!(confirm_matches(&s, Some("51")).is_err());
        assert!(confirm_matches(&s, None).is_err());
    }

    #[test]
    fn a_key_is_shown_only_as_prefix_and_fingerprint() {
        let key = "mfi_abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG";
        assert_eq!(key_prefix(key), "mfi_abcd");
        let print = key_fingerprint(key);
        assert_eq!(print.len(), 12);
        assert!(!key.contains(&print));
        assert_eq!(print, key_fingerprint(key));
    }

    #[test]
    fn secret_arguments_never_reach_the_audit_log() {
        let args = json!({ "site": 3, "token": "mfg_x", "nested": { "Ingest_Key": "mfi_y" } });
        let kept = redact(&args);
        assert_eq!(kept["site"], 3);
        assert_eq!(kept["token"], "[redacted]");
        assert_eq!(kept["nested"]["Ingest_Key"], "[redacted]");
    }

    #[test]
    fn an_organisation_is_found_by_name_slug_or_id() {
        let org = |n: u128, name: &str, slug: &str| orgs::Organization {
            id: Uuid::from_u128(n),
            name: name.into(),
            slug: slug.into(),
            owner_id: Uuid::from_u128(100),
            created_at: Utc::now(),
        };
        let all = vec![
            org(1, "Websites", "websites"),
            org(2, "face.gay", "face-gay"),
        ];
        assert_eq!(pick_org(&all, "websites").unwrap().id, Uuid::from_u128(1));
        assert_eq!(pick_org(&all, "face-gay").unwrap().id, Uuid::from_u128(2));
        assert_eq!(
            pick_org(&all, &Uuid::from_u128(2).to_string()).unwrap().id,
            Uuid::from_u128(2)
        );
        let missing = pick_org(&all, "Other").unwrap_err().to_string();
        assert!(missing.contains("Websites"), "{missing}");
    }
}
