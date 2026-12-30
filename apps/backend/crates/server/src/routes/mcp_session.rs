//! The MCP session: who is calling, for the request being served.
//!
//! `initialize` opens a session and answers with an `Mcp-Session-Id`. The
//! session keeps what the client said about itself there (`clientInfo` name
//! and version) and the protocol revision the two sides agreed on, in Valkey
//! for a day. Three readers use it: the audit label of a write ([`via`]), the
//! reporter of a feedback report ([`client_name`]), and the endpoint's own
//! measurement ([`super::mcp_meter`]). A client that never sends the header
//! back loses only those.
//!
//! The session id is a bearer value on this transport: whoever holds it speaks
//! in the session. So it is stored only as a digest (the Valkey key), and the
//! measurement records a keyed digest of it, never the id.
//!
//! A session belongs to one credential, the key or the OAuth grant ([`holder`]).
//! A session opened without one (a client that lists the tools before it
//! signs in) belongs to the first credential that uses it, and lives only
//! [`UNBOUND_TTL`] until then. A request with another credential reads the
//! session as unknown, and one without a credential cannot use a session that
//! has one.

use std::future::Future;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::extract::{AuthMethod, AuthUser};
use crate::state::AppState;

/// How long a session is remembered.
const SESSION_TTL: u32 = 24 * 60 * 60;

/// How long a session without a credential is remembered: enough to connect,
/// list the tools and sign in.
const UNBOUND_TTL: u32 = 10 * 60;

/// Longest client name or version kept.
const MAX_CLIENT_LABEL: usize = 80;

/// The name of a client that gives none.
pub(crate) const UNNAMED_CLIENT: &str = "unnamed MCP client";

/// A client's name or version as it said it, trimmed and cut.
pub(crate) fn label(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(MAX_CLIENT_LABEL).collect())
}

/// What a session remembers of its client.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ClientFacts {
    /// `clientInfo.name`, or `unnamed MCP client`.
    pub(crate) name: String,
    /// `clientInfo.version`, when the client sent one.
    #[serde(default)]
    pub(crate) version: Option<String>,
    /// The revision `initialize` agreed on.
    #[serde(default)]
    pub(crate) protocol: Option<String>,
    /// The credential the session belongs to ([`holder`]); `None` until one
    /// uses it.
    #[serde(default)]
    pub(crate) holder: Option<String>,
}

/// What a session id gives a request.
#[derive(Debug, PartialEq)]
pub(crate) enum Join {
    /// The session, bound to the request's credential if it had none.
    Joined(ClientFacts),
    /// No such session, it expired, or another credential holds it.
    Unknown,
    /// The request has no credential, and the session has one.
    Bound,
}

/// The credential a session is bound to: the key, or the OAuth grant, so a
/// refreshed access token keeps its session.
pub(crate) fn holder(auth: &AuthUser) -> String {
    match auth.method {
        AuthMethod::ApiKey(id) => format!("key:{id}"),
        AuthMethod::OAuth(id) => format!("oauth:{id}"),
        AuthMethod::Session(id) => format!("session:{id}"),
    }
}

/// The caller of the request being served.
#[derive(Debug, Clone, Default)]
pub(crate) struct Caller {
    /// The session's facts, when the request named a known session or opened one.
    pub(crate) client: Option<ClientFacts>,
    /// Keyed digest of the session id, 32 hex characters; empty without a session.
    pub(crate) session_hash: String,
    /// The revision in the request's `MCP-Protocol-Version` header, if any.
    pub(crate) protocol_header: Option<String>,
}

impl Caller {
    /// The revision in force: the session's, else the request header's.
    pub(crate) fn protocol(&self) -> Option<&str> {
        self.client
            .as_ref()
            .and_then(|c| c.protocol.as_deref())
            .or(self.protocol_header.as_deref())
    }
}

tokio::task_local! {
    /// The caller, for the request being served.
    static CALLER: Caller;
}

/// Run `work` with `caller` as the request's caller.
pub(crate) async fn scope<F: Future>(caller: Caller, work: F) -> F::Output {
    CALLER.scope(caller, work).await
}

/// The caller of the request being served, inside [`scope`].
pub(crate) fn current() -> Option<Caller> {
    CALLER.try_with(Clone::clone).ok()
}

/// The calling MCP client's `clientInfo.name`, when its session is known.
pub fn client_name() -> Option<String> {
    CALLER
        .try_with(|c| c.client.as_ref().map(|f| f.name.clone()))
        .ok()
        .flatten()
}

/// How an audit label names the MCP side of a change: the client's own name
/// when its session gave one, `MCP` otherwise. `None` outside an MCP call, so
/// a change made through the HTTP API keeps its plain label.
pub fn via() -> Option<String> {
    CALLER
        .try_with(|c| match &c.client {
            Some(facts) => format!("{} (MCP)", facts.name),
            None => "MCP".to_string(),
        })
        .ok()
}

/// The Valkey key a session lives under.
fn session_key(id: &str) -> String {
    format!("mf:mcp:session:{}", micaforge_core::crypto::token_hash(id))
}

/// A session id as a client sent it, or `None` for none or a malformed one.
pub(crate) fn clean_id(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 128)
        .map(str::to_string)
}

/// A stored session as facts. A session opened before the version and
/// revision were kept holds only the name, as a bare string.
fn facts_of(value: Value) -> Option<ClientFacts> {
    match value {
        Value::String(name) => Some(ClientFacts {
            name,
            ..ClientFacts::default()
        }),
        value => serde_json::from_value(value).ok(),
    }
}

/// What a session bound to `stored` gives a request holding `caller`, before
/// any write: `Ok(true)` when the caller must first bind it.
fn admits(stored: Option<&str>, caller: Option<&str>) -> Result<bool, Join> {
    match (stored, caller) {
        (None, None) => Ok(false),
        (None, Some(_)) => Ok(true),
        (Some(stored), Some(caller)) if stored == caller => Ok(false),
        (Some(_), Some(_)) => Err(Join::Unknown),
        (Some(_), None) => Err(Join::Bound),
    }
}

/// The session `id` for a request holding `caller` (`None` without a
/// credential). Unknown, expired or unreadable is [`Join::Unknown`].
pub(crate) async fn join(st: &AppState, id: &str, caller: Option<&str>) -> Join {
    let key = session_key(id);
    // Two tries: a client that signed in may send two requests at once, and
    // the one that loses the race to bind finds the session already its own.
    for _ in 0..2 {
        let snapshot = match st.kv.get_snapshot::<Value>(&key).await {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return Join::Unknown,
            Err(e) => {
                tracing::warn!(error = %e, "could not read an mcp session");
                return Join::Unknown;
            }
        };
        let Some(mut facts) = facts_of(snapshot.value.clone()) else {
            return Join::Unknown;
        };
        match admits(facts.holder.as_deref(), caller) {
            Err(miss) => return miss,
            Ok(false) => return Join::Joined(facts),
            Ok(true) => {}
        }
        facts.holder = caller.map(str::to_string);
        let Ok(next) = serde_json::to_value(&facts) else {
            return Join::Unknown;
        };
        match st.kv.swap_json(&key, &snapshot, Some(&next)).await {
            Ok(true) => {
                // Bound: the session now lives as long as any other.
                if let Err(e) = st.kv.set_json(&key, &facts, Some(SESSION_TTL)).await {
                    tracing::warn!(error = %e, "could not extend an mcp session");
                }
                return Join::Joined(facts);
            }
            Ok(false) => continue,
            Err(e) => {
                tracing::warn!(error = %e, "could not bind an mcp session");
                return Join::Unknown;
            }
        }
    }
    Join::Unknown
}

/// Open a session for `facts`, and return its id.
///
/// A store that will not take it costs only the session, not the call: the id
/// is still answered, and later requests read as sessionless.
pub(crate) async fn open(st: &AppState, facts: &ClientFacts) -> String {
    let id = micaforge_core::crypto::random_token(24);
    let ttl = if facts.holder.is_some() {
        SESSION_TTL
    } else {
        UNBOUND_TTL
    };
    if let Err(e) = st.kv.set_json(&session_key(&id), facts, Some(ttl)).await {
        tracing::warn!(error = %e, "could not store an mcp session");
    }
    id
}

/// End a session, for `DELETE /api/mcp`, when `caller` may use it.
pub(crate) async fn close(st: &AppState, id: &str, caller: &str) {
    if !matches!(join(st, id, Some(caller)).await, Join::Joined(_)) {
        return;
    }
    if let Err(e) = st.kv.del(&session_key(id)).await {
        tracing::warn!(error = %e, "could not end an mcp session");
    }
}

/// The keyed digest the measurement records for a session id: 32 hex
/// characters, like `@micaforge/sdk-server`'s, keyed off the install's secret
/// so it groups one session's calls and cannot be turned back into the id.
pub(crate) fn digest(st: &AppState, id: &str) -> String {
    let key = micaforge_core::crypto::derive_key(&st.cfg.secret_key_base, "mcp-session-digest");
    let mut hex = micaforge_core::crypto::keyed_digest(&key, &[id]);
    hex.truncate(32);
    hex
}

/// The facts an `initialize` request in the payload gives, with the revision
/// `negotiate` picks for it.
pub(crate) fn from_initialize(
    payload: &Value,
    negotiate: fn(Option<&str>) -> &'static str,
) -> Option<ClientFacts> {
    let items: Vec<&Value> = match payload {
        Value::Array(items) => items.iter().collect(),
        one => vec![one],
    };
    let init = items
        .into_iter()
        .find(|item| item.get("method").and_then(Value::as_str) == Some("initialize"))?;
    let params = &init["params"];
    let client = &params["clientInfo"];
    Some(ClientFacts {
        name: label(&client["name"]).unwrap_or_else(|| UNNAMED_CLIENT.into()),
        version: label(&client["version"]),
        protocol: Some(negotiate(label(&params["protocolVersion"]).as_deref()).to_string()),
        holder: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn newest(_: Option<&str>) -> &'static str {
        "2025-11-25"
    }

    #[test]
    fn initialize_names_the_client_for_its_session() {
        let one = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18",
                        "clientInfo": { "name": "Claude Code", "version": "2.1" } } });
        let facts = from_initialize(&one, newest).unwrap();
        assert_eq!(facts.name, "Claude Code");
        assert_eq!(facts.version.as_deref(), Some("2.1"));
        assert_eq!(facts.protocol.as_deref(), Some("2025-11-25"));

        let batch = json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }, one]);
        assert_eq!(from_initialize(&batch, newest).unwrap().name, "Claude Code");

        let nameless = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} });
        let facts = from_initialize(&nameless, newest).unwrap();
        assert_eq!(facts.name, "unnamed MCP client");
        assert_eq!(facts.version, None);

        let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call" });
        assert_eq!(from_initialize(&call, newest), None);
    }

    #[test]
    fn a_session_id_is_bounded() {
        assert_eq!(clean_id(Some(" abc ")).as_deref(), Some("abc"));
        assert_eq!(clean_id(Some("")), None);
        assert_eq!(clean_id(Some(&"x".repeat(129))), None);
        assert_eq!(clean_id(None), None);
    }

    #[test]
    fn the_revision_falls_back_to_the_header() {
        let mut caller = Caller {
            protocol_header: Some("2025-06-18".into()),
            ..Caller::default()
        };
        assert_eq!(caller.protocol(), Some("2025-06-18"));
        caller.client = Some(ClientFacts {
            name: "x".into(),
            version: None,
            protocol: Some("2025-11-25".into()),
            holder: None,
        });
        assert_eq!(caller.protocol(), Some("2025-11-25"));
    }

    #[test]
    fn a_session_belongs_to_the_first_credential_that_uses_it() {
        // Opened without a credential: open to no credential, bound by the first.
        assert_eq!(admits(None, None), Ok(false));
        assert_eq!(admits(None, Some("key:a")), Ok(true));
        // Bound: its own credential only.
        assert_eq!(admits(Some("key:a"), Some("key:a")), Ok(false));
        assert_eq!(admits(Some("key:a"), Some("key:b")), Err(Join::Unknown));
        assert_eq!(admits(Some("key:a"), Some("oauth:a")), Err(Join::Unknown));
        assert_eq!(admits(Some("key:a"), None), Err(Join::Bound));
    }

    #[test]
    fn a_stored_session_reads_with_its_holder() {
        let bound = json!({ "name": "c", "protocol": "2025-11-25", "holder": "oauth:g" });
        assert_eq!(facts_of(bound).unwrap().holder.as_deref(), Some("oauth:g"));
        // Sessions stored before holders were kept read as unbound.
        let old = json!({ "name": "c", "protocol": "2025-11-25" });
        assert_eq!(facts_of(old).unwrap().holder, None);
        assert_eq!(facts_of(json!("c")).unwrap().name, "c");
    }
}
