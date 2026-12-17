//! `GET /api/share/{slug}/badge.svg`: one figure of a shared dashboard, as an
//! image a README or a footer can carry.
//!
//! Open-source projects publish their traffic as a trust signal, and the place
//! they do it is a README, which takes an image and nothing else. A badge reads
//! the same share a `/share/{slug}` page reads, under the same rules:
//!
//! - **What it reads.** A public site's slug, or a share link that is live and
//!   has no password. A password-protected link has no badge: its unlock
//!   token lives an hour, and an image in a README cannot renew one.
//! - **What it shows.** `visitors` and `pageviews` need the `overview` scope;
//!   `agent_fetches` (AI crawls) needs `agents`. People only for the first two,
//!   as the shared dashboard reads them.
//! - **What it says about anything else.** An unknown, expired, locked or
//!   out-of-scope slug is the same `404`, so a badge URL never tells a stranger
//!   which slugs exist.
//!
//! The share is resolved on every request, so revoking a link or unpublishing
//! a site stops its badge at once. The figure is cached per site, metric and
//! window for [`TTL`], so a README read by thousands costs one query per
//! window, and the response says it may be cached for as long.

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use chrono::Utc;
use chrono_tz::Tz;
use micaforge_core::time::resolve_range;
use micaforge_core::{Audience, Compare, Error, Granularity, QueryEnvelope, Result};
use micaforge_query::{agents_q, stats};
use serde::Deserialize;

use super::sites::{load_share_link_by_slug, public_site_by_slug, share_scopes_of};
use crate::error::ApiError;
use crate::state::AppState;

/// How long one figure is kept, and how long a client may cache the image.
const TTL: Duration = Duration::from_secs(600);

/// Most figures held at once. Past it the cache starts again.
const MAX_CACHED: usize = 2048;

/// The route.
pub fn router() -> Router<AppState> {
    Router::new().route("/api/share/{link}/badge.svg", get(badge))
}

/// What a badge counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BadgeMetric {
    /// Distinct visitors.
    Visitors,
    /// Pageviews.
    Pageviews,
    /// AI crawler fetches.
    AgentFetches,
}

impl BadgeMetric {
    /// Parse `?metric=`; absent is visitors.
    pub fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.map(str::trim).unwrap_or("") {
            "" | "visitors" => Ok(BadgeMetric::Visitors),
            "pageviews" => Ok(BadgeMetric::Pageviews),
            "agent_fetches" => Ok(BadgeMetric::AgentFetches),
            other => Err(Error::validation(
                "metric",
                format!("unknown metric `{other}`, expected visitors, pageviews or agent_fetches"),
            )),
        }
    }

    /// The share scope that must be granted to read it.
    pub fn scope(self) -> &'static str {
        match self {
            BadgeMetric::Visitors | BadgeMetric::Pageviews => "overview",
            BadgeMetric::AgentFetches => "agents",
        }
    }

    /// The words on the badge's left half.
    fn label(self) -> &'static str {
        match self {
            BadgeMetric::Visitors => "visitors",
            BadgeMetric::Pageviews => "pageviews",
            BadgeMetric::AgentFetches => "AI crawls",
        }
    }

    /// The right half's fill: people blue ink, or AI orange ink. Both carry
    /// white text above 4.5:1.
    fn fill(self) -> &'static str {
        match self {
            BadgeMetric::AgentFetches => "#c2410c",
            _ => "#1d4fd7",
        }
    }
}

/// The windows a badge offers, with the words for each.
const WINDOWS: [(&str, &str); 4] = [
    ("7d", "7 days"),
    ("30d", "30 days"),
    ("90d", "90 days"),
    ("12mo", "12 months"),
];

/// Parse `?range=`; absent is 30 days. Returns the wire form and its words.
pub fn parse_window(raw: Option<&str>) -> Result<(&'static str, &'static str)> {
    let raw = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("30d");
    WINDOWS
        .iter()
        .find(|(k, _)| *k == raw)
        .copied()
        .ok_or_else(|| Error::validation("range", "expected 7d, 30d, 90d or 12mo"))
}

#[derive(Debug, Deserialize)]
struct BadgeQuery {
    #[serde(default)]
    metric: Option<String>,
    #[serde(default)]
    range: Option<String>,
}

/// `GET /api/share/{slug}/badge.svg`.
async fn badge(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<BadgeQuery>,
) -> std::result::Result<Response, ApiError> {
    let metric = BadgeMetric::parse(q.metric.as_deref())?;
    let (window, words) = parse_window(q.range.as_deref())?;
    let (site_id, tz) = open_share(&st, &slug, metric.scope()).await?;

    let key = (site_id, metric, window);
    let value = match cached(key) {
        Some(v) => v,
        None => {
            let v = measure(&st, site_id, tz, metric, window).await?;
            remember(key, v);
            v
        }
    };

    let svg = render(
        &format!("{}, {words}", metric.label()),
        &compact(value),
        metric.fill(),
    );
    let mut res = (StatusCode::OK, svg).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("image/svg+xml; charset=utf-8"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=600"),
    );
    // An SVG opened on its own is a document: it may not run anything.
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    Ok(res)
}

/// The site behind an open share that grants `scope`, with its zone. Anything
/// else is the one `404`.
async fn open_share(st: &AppState, slug: &str, scope: &str) -> Result<(u16, Tz)> {
    let hidden = || Error::not_found("badge");
    let slug = slug.trim();
    let (site_uuid, scopes) = if let Some(link) = load_share_link_by_slug(&st.pg, slug).await? {
        if link.password_hash.is_some() || !link.is_live(Utc::now()) {
            return Err(hidden());
        }
        (link.site_id, share_scopes_of(&link.scopes))
    } else if let Some(site) = public_site_by_slug(&st.pg, slug).await? {
        // A public site carries every scope.
        (site.id, vec![scope.to_string()])
    } else {
        return Err(hidden());
    };
    if !scopes.iter().any(|s| s == scope) {
        return Err(hidden());
    }
    let site = micaforge_store::models::sites::get(&st.pg, site_uuid)
        .await
        .map_err(|_| hidden())?;
    let tz = Tz::from_str(&site.timezone).unwrap_or(chrono_tz::UTC);
    Ok((site.site_id_u16(), tz))
}

/// Read the figure from the event store.
async fn measure(
    st: &AppState,
    site: u16,
    tz: Tz,
    metric: BadgeMetric,
    window: &str,
) -> Result<u64> {
    let env = QueryEnvelope {
        site,
        range: resolve_range(Some(window), None, None, tz)?,
        compare: Compare::None,
        granularity: Granularity::Day,
        filters: None,
        audience: match metric {
            BadgeMetric::AgentFetches => Audience::Agent,
            _ => Audience::Human,
        },
        limit: 1,
        page: 1,
    };
    Ok(match metric {
        BadgeMetric::Visitors => stats::overview(&st.ch, &env).await?.visitors,
        BadgeMetric::Pageviews => stats::overview(&st.ch, &env).await?.pageviews,
        BadgeMetric::AgentFetches => agents_q::overview(&st.ch, &env).await?.fetches,
    })
}

type Key = (u16, BadgeMetric, &'static str);

fn cache() -> &'static Mutex<HashMap<Key, (Instant, u64)>> {
    static CACHE: OnceLock<Mutex<HashMap<Key, (Instant, u64)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached(key: Key) -> Option<u64> {
    let map = cache().lock().ok()?;
    map.get(&key)
        .filter(|(at, _)| at.elapsed() < TTL)
        .map(|(_, v)| *v)
}

fn remember(key: Key, value: u64) {
    if let Ok(mut map) = cache().lock() {
        if map.len() >= MAX_CACHED {
            map.clear();
        }
        map.insert(key, (Instant::now(), value));
    }
}

/// A count in at most four characters: `999`, `1.2k`, `12.3k`, `123k`, `1.2M`.
pub fn compact(n: u64) -> String {
    fn scaled(n: u64, unit: u64, suffix: &str) -> String {
        let v = n as f64 / unit as f64;
        if v < 100.0 {
            // One decimal, cut rather than rounded, so 999,999 never reads 1000k.
            let tenths = (v * 10.0).floor() / 10.0;
            let s = format!("{tenths:.1}");
            format!("{}{suffix}", s.trim_end_matches(".0"))
        } else {
            format!("{}{suffix}", v.floor() as u64)
        }
    }
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => scaled(n, 1_000, "k"),
        1_000_000..=999_999_999 => scaled(n, 1_000_000, "M"),
        _ => scaled(n, 1_000_000_000, "B"),
    }
}

/// Approximate advance width of `c` at 11px in Verdana, the font badges have
/// always used. `textLength` pins the drawn width to this, so a reader whose
/// fallback font is narrower or wider still sees the text fit its half.
fn char_width(c: char) -> f64 {
    match c {
        ' ' => 3.9,
        '.' | ',' | ':' | 'i' | 'j' | 'l' | '\'' | '!' | '|' => 3.4,
        'f' | 't' | 'r' | 'I' => 4.6,
        'm' | 'w' | 'M' | 'W' => 9.9,
        '0'..='9' => 7.0,
        'A'..='Z' => 7.6,
        _ => 6.6,
    }
}

fn text_width(s: &str) -> f64 {
    s.chars().map(char_width).sum::<f64>().round()
}

/// Escape text for an SVG text node or attribute.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The badge: a dark label half and a coloured value half, 20px tall.
pub fn render(label: &str, value: &str, fill: &str) -> String {
    const PAD: f64 = 6.0;
    let lw = text_width(label);
    let vw = text_width(value);
    let left = lw + 2.0 * PAD;
    let right = vw + 2.0 * PAD;
    let total = left + right;
    let (label, value) = (escape(label), escape(value));
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{total}" height="20" role="img" aria-label="{label}: {value}"><title>{label}: {value}</title><clipPath id="r"><rect width="{total}" height="20" rx="4"/></clipPath><g clip-path="url(#r)"><rect width="{left}" height="20" fill="#18181b"/><rect x="{left}" width="{right}" height="20" fill="{fill}"/></g><g fill="#fff" font-family="Verdana,Geneva,DejaVu Sans,sans-serif" font-size="11"><text x="{lx}" y="14" textLength="{lw}">{label}</text><text x="{vx}" y="14" textLength="{vw}">{value}</text></g></svg>"##,
        lx = PAD,
        vx = left + PAD,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_fits_in_four_characters() {
        assert_eq!(compact(0), "0");
        assert_eq!(compact(999), "999");
        assert_eq!(compact(1_000), "1k");
        assert_eq!(compact(1_250), "1.2k");
        assert_eq!(compact(12_345), "12.3k");
        assert_eq!(compact(123_456), "123k");
        assert_eq!(compact(999_999), "999k", "cut, never rounded up to 1000k");
        assert_eq!(compact(1_500_000), "1.5M");
        assert_eq!(compact(2_000_000_000), "2B");
    }

    #[test]
    fn metrics_and_windows_parse_with_their_scopes() {
        assert_eq!(BadgeMetric::parse(None).unwrap(), BadgeMetric::Visitors);
        assert_eq!(
            BadgeMetric::parse(Some("pageviews")).unwrap().scope(),
            "overview"
        );
        assert_eq!(
            BadgeMetric::parse(Some("agent_fetches")).unwrap().scope(),
            "agents"
        );
        assert!(BadgeMetric::parse(Some("revenue")).is_err());
        assert_eq!(parse_window(None).unwrap(), ("30d", "30 days"));
        assert_eq!(parse_window(Some("12mo")).unwrap().1, "12 months");
        assert!(parse_window(Some("all")).is_err(), "no unbounded scan");
        assert!(parse_window(Some("1d")).is_err());
    }

    #[test]
    fn the_badge_is_an_accessible_svg_with_its_text_escaped() {
        let svg = render("visitors, 30 days", "12.3k", "#1d4fd7");
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.contains("role=\"img\""));
        assert!(svg.contains("<title>visitors, 30 days: 12.3k</title>"));
        assert!(svg.contains("fill=\"#1d4fd7\""));
        assert!(!svg.contains("<script"));

        let hostile = render("<script>&\"", "1", "#1d4fd7");
        assert!(hostile.contains("&lt;script&gt;&amp;&quot;"));
        assert!(!hostile.contains("<script>"));
    }

    #[test]
    fn the_halves_grow_with_their_text() {
        let width = |svg: &str| -> f64 {
            let at = svg.find("width=\"").unwrap() + 7;
            svg[at..].split('"').next().unwrap().parse().unwrap()
        };
        let short = render("visitors, 7 days", "9", "#1d4fd7");
        let long = render("visitors, 12 months", "123k", "#1d4fd7");
        assert!(width(&long) > width(&short));
    }

    #[test]
    fn a_figure_is_cached_per_site_metric_and_window() {
        let key = (65_000, BadgeMetric::Pageviews, "7d");
        assert_eq!(cached(key), None);
        remember(key, 42);
        assert_eq!(cached(key), Some(42));
        assert_eq!(cached((65_000, BadgeMetric::Visitors, "7d")), None);
        assert_eq!(cached((65_000, BadgeMetric::Pageviews, "30d")), None);
    }
}

/// The route through the whole router, on real Postgres and Valkey: which
/// shares answer, and that every refusal is the same `404`. ClickHouse is not
/// reached: the one figure read is put in the cache first. Opt in with
/// `MICAFORGE_TEST_DATABASE_URL` and `MICAFORGE_TEST_REDIS_URL` and
/// `cargo test -p micaforge-server -- --ignored`.
#[cfg(test)]
mod live {
    use axum::body::Body;
    use axum::http::Request;
    use micaforge_core::new_id;
    use micaforge_store::models::sites;
    use serde_json::json;
    use tower::ServiceExt;

    use super::*;
    use crate::routes::oauth::harness::Harness;

    async fn get(h: &Harness, uri: &str) -> (u16, Option<String>, String) {
        let app = crate::routes::router(&h.st.cfg).with_state(h.st.clone());
        let res = app
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status().as_u16();
        let kind = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, kind, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    #[ignore = "needs Postgres and Valkey"]
    async fn only_an_open_share_with_the_scope_has_a_badge() {
        let h = Harness::new().await;
        let owner = h.person("badge@example.com").await;
        let site = sites::create(&h.st.pg, new_id(), owner.org, "example.com", "Docs", "UTC")
            .await
            .unwrap();
        let n = site.site_id_u16();
        let link =
            |slug: &'static str, password: Option<&'static str>, scopes: serde_json::Value| {
                let pg = h.st.pg.clone();
                let id = site.id;
                async move {
                    sites::create_share_link(&pg, new_id(), id, slug, password, None, &scopes)
                        .await
                        .unwrap()
                }
            };
        link("open-overview", None, json!(["overview"])).await;
        link(
            "locked",
            Some("$argon2id$v=19$m=1,t=1,p=1$c2FsdA$aGFzaA"),
            json!(["overview", "agents"]),
        )
        .await;

        remember((n, BadgeMetric::Visitors, "30d"), 12_345);
        let (status, kind, body) = get(&h, "/api/share/open-overview/badge.svg").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(kind.as_deref(), Some("image/svg+xml; charset=utf-8"));
        assert!(body.contains("visitors, 30 days: 12.3k"), "{body}");

        // Out of scope, locked, unknown: one answer for all three.
        for uri in [
            "/api/share/open-overview/badge.svg?metric=agent_fetches",
            "/api/share/locked/badge.svg",
            "/api/share/nobody-has-this/badge.svg",
        ] {
            let (status, _, _) = get(&h, uri).await;
            assert_eq!(status, 404, "{uri}");
        }
        let (status, _, _) = get(&h, "/api/share/open-overview/badge.svg?range=all").await;
        assert_eq!(status, 422);

        h.finish().await;
    }
}
