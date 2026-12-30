//! The 2026-07-28 revision of MCP, beside the older ones, on `POST /api/mcp`.
//!
//! This revision has no `initialize` and no session. Each request says in
//! `params._meta` which revision it speaks and which client sent it, and the
//! transport repeats three of those fields as headers. So a request with that
//! `_meta` is answered by the rules here, and one without it by the older
//! rules in [`super::mcp`].

use axum::http::{HeaderMap, StatusCode};
use base64::Engine as _;
use serde_json::{json, Value};

use super::mcp::{
    header_text, server_info, RpcError, INVALID_PARAMS, METHOD_NOT_FOUND, SUPPORTED_VERSIONS,
};
use super::mcp_session::{label, ClientFacts, UNNAMED_CLIENT};

/// The revision.
pub(crate) const REVISION: &str = "2026-07-28";

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

/// A header does not say what the body says.
const HEADER_MISMATCH: i64 = -32020;
/// A revision this server does not speak.
const UNSUPPORTED_VERSION: i64 = -32022;

/// How long a client may keep a list. The lists change only with a release.
const CACHE_MS: u64 = 3_600_000;

/// The error for a revision this server does not speak, for both eras.
pub(crate) fn unsupported(asked: &str) -> RpcError {
    let supported: Vec<&str> = std::iter::once(REVISION)
        .chain(SUPPORTED_VERSIONS.iter().copied())
        .collect();
    RpcError {
        code: UNSUPPORTED_VERSION,
        message: format!(
            "this server does not speak MCP revision `{asked}`; it speaks {}",
            supported.join(", ")
        ),
        data: Some(json!({ "supported": supported, "requested": asked })),
    }
}

/// True for a request of this revision, false for one of the older ones. The
/// error is for a request whose headers and body do not agree.
pub(crate) fn speaks(headers: &HeaderMap, payload: &Value) -> Result<bool, RpcError> {
    let mismatch = |message: String| RpcError::protocol(HEADER_MISMATCH, message);
    let in_header = header_text(headers, "mcp-protocol-version");
    let params = &payload["params"];
    let Some(version) = params["_meta"][META_VERSION].as_str() else {
        return match in_header.as_deref() {
            Some(REVISION) => Err(mismatch(format!(
                "revision {REVISION} takes one request per POST, with `{META_VERSION}` in its `params._meta`"
            ))),
            Some(asked) if !SUPPORTED_VERSIONS.contains(&asked) => Err(unsupported(asked)),
            _ => Ok(false),
        };
    };

    let method = payload["method"].as_str().unwrap_or_default();
    let named = match method {
        "tools/call" | "prompts/get" => params["name"].as_str(),
        "resources/read" => params["uri"].as_str(),
        _ => None,
    };
    for (header, wanted) in [
        ("MCP-Protocol-Version", Some(version)),
        ("Mcp-Method", Some(method)),
        ("Mcp-Name", named),
    ] {
        let Some(wanted) = wanted else { continue };
        if header_text(headers, header).map(decoded).as_deref() != Some(wanted) {
            return Err(mismatch(format!(
                "the `{header}` header must be `{wanted}`, as in the request body"
            )));
        }
    }
    if version == REVISION {
        Ok(true)
    } else {
        Err(unsupported(version))
    }
}

/// A header value, out of the Base64 form that carries text a header cannot.
fn decoded(value: String) -> String {
    value
        .strip_prefix("=?base64?")
        .and_then(|rest| rest.strip_suffix("?="))
        .and_then(|text| base64::engine::general_purpose::STANDARD.decode(text).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or(value)
}

/// What the request says about its client, for the audit label and the
/// measurement. The older revisions say it once, in `initialize`.
pub(crate) fn client(payload: &Value) -> ClientFacts {
    let info = &payload["params"]["_meta"][META_CLIENT];
    ClientFacts {
        name: label(&info["name"]).unwrap_or_else(|| UNNAMED_CLIENT.into()),
        version: label(&info["version"]),
        protocol: Some(REVISION.into()),
        holder: None,
    }
}

/// The answer to `server/discover`, which takes the place of `initialize`.
pub(crate) fn discover(capabilities: Value, instructions: &str) -> Value {
    json!({
        "supportedVersions": [REVISION],
        "capabilities": capabilities,
        "instructions": instructions,
    })
}

/// Add what this revision asks of an answer to `method`, and give its status.
pub(crate) fn finish(method: &str, reply: &mut Value) -> StatusCode {
    if let Some(result) = reply.get_mut("result") {
        result["resultType"] = json!("complete");
        result["_meta"][META_SERVER] = server_info();
        let scope = match method {
            // The same catalogue for every caller.
            "server/discover"
            | "tools/list"
            | "prompts/list"
            | "resources/list"
            | "resources/templates/list" => Some("public"),
            "resources/read" => Some("private"),
            _ => None,
        };
        if let Some(scope) = scope {
            result["ttlMs"] = json!(CACHE_MS);
            result["cacheScope"] = json!(scope);
        }
        return StatusCode::OK;
    }
    if method == "resources/read" {
        // A resource that does not exist has no code of its own any more.
        reply["error"]["code"] = json!(INVALID_PARAMS);
    }
    if reply["error"]["code"] == METHOD_NOT_FOUND {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::OK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, params: Value) -> Value {
        let mut params = params;
        params["_meta"] = json!({ META_VERSION: REVISION,
            META_CLIENT: { "name": "Claude Code", "version": "3.0" } });
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(k, v)| {
                (
                    k.parse::<axum::http::HeaderName>().unwrap(),
                    v.parse().unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn a_request_with_its_metadata_speaks_this_revision() {
        let list = request("tools/list", json!({}));
        let sent = headers(&[
            ("mcp-protocol-version", REVISION),
            ("mcp-method", "tools/list"),
        ]);
        assert!(speaks(&sent, &list).unwrap());
        let facts = client(&list);
        assert_eq!(facts.name, "Claude Code");
        assert_eq!(facts.version.as_deref(), Some("3.0"));
        assert_eq!(facts.protocol.as_deref(), Some(REVISION));
    }

    #[test]
    fn the_older_revisions_are_left_to_their_own_rules() {
        let old = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        assert!(!speaks(&HeaderMap::new(), &old).unwrap());
        assert!(!speaks(&headers(&[("mcp-protocol-version", "2025-11-25")]), &old).unwrap());
        assert!(!speaks(&HeaderMap::new(), &json!([old])).unwrap());

        let unknown =
            speaks(&headers(&[("mcp-protocol-version", "1999-01-01")]), &old).unwrap_err();
        assert_eq!(unknown.code, UNSUPPORTED_VERSION);
        let data = unknown.data.unwrap();
        assert_eq!(data["requested"], "1999-01-01");
        assert_eq!(data["supported"][0], REVISION);
        assert_eq!(data["supported"][1], SUPPORTED_VERSIONS[0]);
    }

    #[test]
    fn headers_must_say_what_the_body_says() {
        let call = request("tools/call", json!({ "name": "list_sites" }));
        let base = [
            ("mcp-protocol-version", REVISION),
            ("mcp-method", "tools/call"),
        ];
        let error = speaks(&headers(&base), &call).unwrap_err();
        assert_eq!(error.code, HEADER_MISMATCH);
        assert!(error.message.contains("Mcp-Name"), "{}", error.message);

        for (name, right) in [
            ("list_sites", true),
            ("get_pages", false),
            ("=?base64?bGlzdF9zaXRlcw==?=", true),
        ] {
            let mut sent = base.to_vec();
            sent.push(("mcp-name", name));
            assert_eq!(speaks(&headers(&sent), &call).is_ok(), right, "{name}");
        }
        // The header alone is not enough, and a batch cannot carry the fields.
        let bare = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        assert_eq!(
            speaks(&headers(&base), &bare).unwrap_err().code,
            HEADER_MISMATCH
        );
        assert_eq!(
            speaks(&headers(&base), &json!([bare])).unwrap_err().code,
            HEADER_MISMATCH
        );
    }

    #[test]
    fn an_answer_carries_its_type_and_its_lifetime() {
        let mut list = json!({ "result": { "tools": [] } });
        assert_eq!(finish("tools/list", &mut list), StatusCode::OK);
        assert_eq!(list["result"]["resultType"], "complete");
        assert_eq!(list["result"]["cacheScope"], "public");
        assert_eq!(list["result"]["ttlMs"], CACHE_MS);
        assert_eq!(list["result"]["_meta"][META_SERVER]["name"], "micaforge");

        // A tool's own `_meta` stays, and its answer is not cached.
        let mut call = json!({ "result": { "_meta": { "micaforge.com/error": { "code": "x" } } } });
        finish("tools/call", &mut call);
        assert_eq!(call["result"]["_meta"]["micaforge.com/error"]["code"], "x");
        assert!(call["result"].get("ttlMs").is_none());

        let mut unknown = json!({ "error": { "code": METHOD_NOT_FOUND } });
        assert_eq!(
            finish("logging/setLevel", &mut unknown),
            StatusCode::NOT_FOUND
        );
        let mut missing = json!({ "error": { "code": -32002 } });
        assert_eq!(finish("resources/read", &mut missing), StatusCode::OK);
        assert_eq!(missing["error"]["code"], INVALID_PARAMS);
    }
}
