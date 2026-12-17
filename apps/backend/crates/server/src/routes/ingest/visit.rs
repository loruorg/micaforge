//! Which visit a human hit belongs to.
//!
//! A visitor is the daily digest of the address and the user agent
//! (`docs/CONTRACT.md` §7.2) and a session is that visitor's activity with gaps
//! under thirty minutes. Three things broke one visit into several, and this
//! module is where each is handled:
//!
//! - **A report about a page that was already counted** (`engagement`,
//!   `web_vitals`) arriving after the window closed, from a tab left open,
//!   opened a session with no pageview. It now joins the session its page was
//!   in, or is dropped when that session is gone.
//! - **IPv6 privacy addresses** change the low 64 bits during a visit. The
//!   digest reads the /64 prefix (`identity::digest_address`).
//! - **A changed address in the middle of a visit** (a phone between networks)
//!   made a new visitor. A same-site navigation whose own digest has no open
//!   session joins the session the same device, on the same network, had open
//!   on the page it came from ([`NavLink`]).
//!
//! What is kept is short-lived and salted: the session key holds the session id,
//! its last activity and, after a join, the visitor id the visit started with.
//! The navigation key is a digest of the salt, the user agent, the network
//! and the screen, time zone and language the page reported, and expires with
//! the session window. Neither is written to an event row.

use chrono::Utc;
use micaforge_core::{crypto, EventKind};
use micaforge_enrich::identity::{self, OpenVisit as Stored};

use crate::state::AppState;

/// How long a session key outlives its last activity. Long enough for a page
/// report from a tab left open to find its session, and never past the
/// salt's own day by much.
const SESSION_KEY_TTL: u32 = 6 * 3600;

/// The visit a hit was placed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Visit {
    pub visitor: String,
    pub session: String,
    pub entry_path: String,
}

/// The device facts a same-site navigation is matched on.
#[derive(Debug, Clone, Default)]
pub(super) struct NavLink {
    /// Digest of salt, site, user agent, network and page facts.
    pub key: String,
    /// Path of the page the navigation came from, when the browser said so.
    /// `None` for a navigation inside a single-page app.
    pub from_path: Option<String>,
}

impl NavLink {
    /// Build the link for one hit.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        salt: &[u8],
        site_id: u16,
        user_agent: &str,
        asn: u32,
        screen: (u32, u32),
        timezone: &str,
        language: &str,
        from_path: Option<String>,
    ) -> NavLink {
        let facts = format!(
            "{user_agent}\u{1f}{asn}\u{1f}{}x{}\u{1f}{timezone}\u{1f}{language}",
            screen.0, screen.1
        );
        NavLink {
            key: crypto::visitor_hash(salt, site_id, "nav", &facts),
            from_path,
        }
    }
}

/// True for the kinds that report on a page already counted. They never open a
/// session.
pub(super) fn is_page_report(kind: EventKind) -> bool {
    matches!(kind, EventKind::Engagement | EventKind::WebVitals)
}

/// The navigation key's value: `visitor.session.path`.
fn encode_link(visitor: &str, session: &str, path: &str) -> String {
    format!("{visitor}.{session}.{path}")
}

fn decode_link(raw: &str) -> Option<(String, String, String)> {
    let mut parts = raw.splitn(3, '.');
    let visitor = parts.next().filter(|s| !s.is_empty())?.to_string();
    let session = parts.next().filter(|s| !s.is_empty())?.to_string();
    let path = parts.next().unwrap_or_default().to_string();
    Some((visitor, session, path))
}

fn nav_key(site_id: u16, key: &str) -> String {
    format!("mf:nav:{site_id}:{key}")
}

fn entry_key(site_id: u16, visitor: &str) -> String {
    format!("mf:entry:{site_id}:{visitor}")
}

/// Place one human hit in a visit.
///
/// `visitor` is the hit's own digest. `nav` is set for a same-site navigation.
/// Returns `None` for a page report whose session is gone: there is no visit
/// left to add it to, and opening one would count a visit with no page.
pub(super) async fn place(
    state: &AppState,
    site_id: u16,
    visitor: &str,
    kind: EventKind,
    pathname: &str,
    nav: Option<&NavLink>,
) -> Option<Visit> {
    let now = Utc::now().timestamp();
    let stored = match state.kv.session_for(site_id, visitor).await {
        Ok(raw) => raw.and_then(|r| Stored::parse(&r, now)),
        // The store is down: count the hit in a session of its own rather than
        // lose it.
        Err(_) => {
            return Some(Visit {
                visitor: visitor.to_string(),
                session: identity::new_session_id(),
                entry_path: pathname.to_string(),
            })
        }
    };

    if let Some(open) = stored.as_ref().filter(|s| s.is_live(now)) {
        let visit_visitor = open.visitor.clone().unwrap_or_else(|| visitor.to_string());
        let refreshed = Stored {
            last_seen: now,
            ..open.clone()
        };
        let _ = state
            .kv
            .set_session(site_id, visitor, &refreshed.encode(), SESSION_KEY_TTL)
            .await;
        let entry = entry_of(state, site_id, &visit_visitor, pathname).await;
        return Some(Visit {
            visitor: visit_visitor,
            session: open.session.clone(),
            entry_path: entry,
        });
    }

    if is_page_report(kind) {
        // The page's session closed while the tab sat open. The report still
        // belongs to it; it does not reopen it.
        let closed = stored?;
        let visit_visitor = closed
            .visitor
            .clone()
            .unwrap_or_else(|| visitor.to_string());
        let entry = entry_of(state, site_id, &visit_visitor, pathname).await;
        return Some(Visit {
            visitor: visit_visitor,
            session: closed.session,
            entry_path: entry,
        });
    }

    if let Some(link) = nav {
        if let Some(joined) = join(state, site_id, visitor, link, now).await {
            return Some(joined);
        }
    }

    let session = identity::new_session_id();
    let fresh = Stored {
        session: session.clone(),
        last_seen: now,
        visitor: None,
    };
    let _ = state
        .kv
        .set_session(site_id, visitor, &fresh.encode(), SESSION_KEY_TTL)
        .await;
    let _ = state
        .kv
        .set_json(
            &entry_key(site_id, visitor),
            &pathname.to_string(),
            Some(SESSION_KEY_TTL),
        )
        .await;
    Some(Visit {
        visitor: visitor.to_string(),
        session,
        entry_path: pathname.to_string(),
    })
}

/// Continue the visit the same device had open on the page this navigation
/// came from.
async fn join(
    state: &AppState,
    site_id: u16,
    visitor: &str,
    link: &NavLink,
    now: i64,
) -> Option<Visit> {
    let raw: String = state
        .kv
        .get_json(&nav_key(site_id, &link.key))
        .await
        .ok()
        .flatten()?;
    let (first_visitor, session, last_path) = decode_link(&raw)?;
    if first_visitor == visitor {
        // Same digest: its session closed on its own, so this is a new visit.
        return None;
    }
    if let Some(from) = &link.from_path {
        if from != &last_path {
            return None;
        }
    }
    let alias = Stored {
        session: session.clone(),
        last_seen: now,
        visitor: Some(first_visitor.clone()),
    };
    let _ = state
        .kv
        .set_session(site_id, visitor, &alias.encode(), SESSION_KEY_TTL)
        .await;
    let entry = entry_of(state, site_id, &first_visitor, &last_path).await;
    Some(Visit {
        visitor: first_visitor,
        session,
        entry_path: entry,
    })
}

/// Remember the page a visit is on, for a navigation from a new address.
pub(super) async fn remember_page(
    state: &AppState,
    site_id: u16,
    link: &NavLink,
    visit: &Visit,
    pathname: &str,
) {
    let _ = state
        .kv
        .set_json(
            &nav_key(site_id, &link.key),
            &encode_link(&visit.visitor, &visit.session, pathname),
            Some(identity::SESSION_WINDOW_SECS),
        )
        .await;
}

/// True when the device's last page in this visit was `page`: a history call
/// that changed only the query, which is the same page updated in place.
pub(super) async fn is_same_page(
    state: &AppState,
    site_id: u16,
    link: &NavLink,
    visit: &Visit,
    page: &str,
) -> bool {
    let raw: Option<String> = state
        .kv
        .get_json(&nav_key(site_id, &link.key))
        .await
        .ok()
        .flatten();
    raw.as_deref()
        .and_then(decode_link)
        .is_some_and(|(_, session, path)| session == visit.session && path == page)
}

async fn entry_of(state: &AppState, site_id: u16, visitor: &str, fallback: &str) -> String {
    state
        .kv
        .get_json::<String>(&entry_key(site_id, visitor))
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| fallback.to_string())
}

/// The path of a same-site referrer, or `None` when the referrer is another
/// site or absent.
pub(super) fn same_site_from(referrer: Option<&str>, page_host: &str) -> Option<String> {
    let url = url::Url::parse(referrer?).ok()?;
    let host = url.host_str()?.trim_start_matches("www.");
    (host == page_host.trim_start_matches("www.")).then(|| url.path().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_reports_are_engagement_and_vitals_only() {
        assert!(is_page_report(EventKind::Engagement));
        assert!(is_page_report(EventKind::WebVitals));
        assert!(!is_page_report(EventKind::Pageview));
        assert!(!is_page_report(EventKind::Custom));
    }

    #[test]
    fn links_round_trip_with_dots_in_the_path() {
        let raw = encode_link("v", "s", "/docs/v1.2/");
        assert_eq!(
            decode_link(&raw),
            Some(("v".into(), "s".into(), "/docs/v1.2/".into()))
        );
    }

    #[test]
    fn a_navigation_link_depends_on_every_fact() {
        let base = NavLink::new(
            b"salt",
            1,
            "UA",
            7,
            (1920, 1080),
            "Europe/Lisbon",
            "pt",
            None,
        );
        for other in [
            NavLink::new(
                b"salt2",
                1,
                "UA",
                7,
                (1920, 1080),
                "Europe/Lisbon",
                "pt",
                None,
            ),
            NavLink::new(
                b"salt",
                2,
                "UA",
                7,
                (1920, 1080),
                "Europe/Lisbon",
                "pt",
                None,
            ),
            NavLink::new(
                b"salt",
                1,
                "UA2",
                7,
                (1920, 1080),
                "Europe/Lisbon",
                "pt",
                None,
            ),
            NavLink::new(
                b"salt",
                1,
                "UA",
                8,
                (1920, 1080),
                "Europe/Lisbon",
                "pt",
                None,
            ),
            NavLink::new(
                b"salt",
                1,
                "UA",
                7,
                (1280, 720),
                "Europe/Lisbon",
                "pt",
                None,
            ),
            NavLink::new(
                b"salt",
                1,
                "UA",
                7,
                (1920, 1080),
                "Europe/Paris",
                "pt",
                None,
            ),
            NavLink::new(
                b"salt",
                1,
                "UA",
                7,
                (1920, 1080),
                "Europe/Lisbon",
                "en",
                None,
            ),
        ] {
            assert_ne!(base.key, other.key);
        }
    }

    #[test]
    fn only_a_same_site_referrer_is_a_navigation() {
        assert_eq!(
            same_site_from(Some("https://www.example.com/a/b?x=1"), "example.com"),
            Some("/a/b".to_string())
        );
        assert_eq!(
            same_site_from(Some("https://other.com/a"), "example.com"),
            None
        );
        assert_eq!(same_site_from(None, "example.com"), None);
        assert_eq!(same_site_from(Some(""), "example.com"), None);
    }
}
