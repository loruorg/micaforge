//! `GET` and `POST /api/track/replay`: the session recorder's two calls.
//!
//! The recorder (`packages/sdk/src/plugins/replay.ts`) first asks whether this
//! visit is recorded at all, and only then builds a single frame. The answer
//! and every batch after it pass the same gates as a hit on `/api/track`, in
//! the same order: the site, its hostnames, its address lists, the per-address
//! limit, Do Not Track, and the classifier. Two more are this route's own.
//!
//! **The site's switch.** Replay is off for every site until its owner turns it
//! on (`site_replay`, migration 0057). It is read through a cache of a few
//! seconds, and a change made in the settings drops this process's entry at
//! once ([`forget`]), so switching it off stops the recording even on pages
//! whose script tag still loads the recorder.
//!
//! **People only.** A recording is a record of a person using a page. A batch
//! the classifier does not call human is dropped, not filed as a bot: there is
//! no crawl volume in a stream of mouse positions, and keeping it would only
//! keep a headless browser's screen.
//!
//! ## The session is the one `/api/track` opened
//!
//! The visitor digest is derived exactly as for a hit, and the session is read
//! from the same Valkey key, read only. So a recording's `session_id` is the
//! `session_id` of the same visit's rows in `events`, which is the join the
//! dashboard and the session reader make. A batch never opens a session and
//! never extends one: when the visit has no session (it ended, or no hit has
//! arrived yet) the frames are dropped. Turning replay on must not change how
//! many sessions a site has.
//!
//! ## What is bounded
//!
//! A request body ([`MAX_REPLAY_BODY`]), one frame ([`MAX_FRAME_BYTES`]), the
//! frames of one batch ([`MAX_FRAMES_PER_BATCH`]), and the bytes of one
//! session ([`MAX_SESSION_BYTES`]). A frame's own timestamp is kept, because
//! playback is timing, but one more than [`MAX_CLOCK_SKEW`] from the server's
//! clock is dropped, so no recording lands in a past or future partition.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use serde_json::value::RawValue;
use url::Url;

use micaforge_enrich::{identity, url_norm};
use micaforge_store::ch::ReplayRow;
use micaforge_store::models::sites::{self as sites_model, SiteReplay};

use super::{
    allow, check_origin, classify_browser, daily_salt, flexible_u32, forbidden, glob_match,
    ingest_guard, ip_digest, locate, no_content, normalise_host, parse_page_url, put, resolve_site,
    split_request, BrowserHit, RequestCtx, SiteCtx, SiteLookup, SITE_LOOKUP_BUDGET,
};
use crate::state::AppState;

/// Largest accepted batch body.
///
/// The recorder sends a batch before it passes two megabytes of frames, and
/// one frame is at most [`MAX_FRAME_BYTES`]; the rest is room for the few keys
/// around them.
pub(super) const MAX_REPLAY_BODY: usize = 3 * 1024 * 1024;

/// Largest frame kept, in bytes of JSON.
///
/// A full snapshot of an ordinary page is tens to hundreds of kilobytes, with
/// its stylesheets inlined. The recorder stops rather than send a larger one,
/// so a frame past this did not come from it.
const MAX_FRAME_BYTES: usize = 2 * 1024 * 1024;

/// Most frames kept from one batch. The recorder sends at 500.
const MAX_FRAMES_PER_BATCH: usize = 1_000;

/// Most bytes of frames kept for one session.
///
/// Past this the rest of the session is dropped, batch by batch, so a
/// recording is cut at its end and never has a hole in its middle.
const MAX_SESSION_BYTES: u64 = 32 * 1024 * 1024;

/// How long the per-session byte count is kept after its last write. Longer
/// than any session, and the key names the session, so it never needs to be
/// shorter.
const SESSION_BYTES_TTL_SECS: u32 = 2 * 24 * 60 * 60;

/// Furthest a frame's timestamp may be from the server's clock.
///
/// The same hour the replay detail route looks either side of a recording for
/// its session's events, so a recording that is kept is also one whose
/// session can be found.
const MAX_CLOCK_SKEW: chrono::Duration = chrono::Duration::hours(1);

/// How long a site's replay switch is held in process.
///
/// Short, because "off" has to mean off. A change made on this process applies
/// at once ([`forget`]); this bounds how long another process takes to see it.
const SWITCH_TTL: Duration = Duration::from_secs(10);

/// The rrweb event types the recorder writes: full snapshot, incremental, meta.
const FRAME_TYPES: [u8; 3] = [2, 3, 4];

/// The incremental sources the recorder writes: mutation, mouse move, mouse
/// interaction, scroll, viewport resize, input. The player draws these six.
const SOURCES: std::ops::RangeInclusive<u64> = 0..=5;

// ---------------------------------------------------------------------------
// The two routes
// ---------------------------------------------------------------------------

/// `GET /api/track/replay?s=<site>&u=<page>&a=<automation>` — is this visit
/// recorded?
///
/// Answers `200 { "data": { "record": bool, "mask_text": bool } }` to every
/// request, a stranger's included, and never with an error: the recorder reads
/// `record` and does nothing at all when it is `false`. Never cached, so a
/// switch turned off is obeyed by the next page that loads.
pub(super) async fn decide(State(state): State<AppState>, req: Request) -> Response {
    let query = req.uri().query().unwrap_or_default().to_string();
    let Some((ctx, _)) = split_request(req, 0).await else {
        return answer(None);
    };
    let (mut site, mut page, mut automation) = (0u32, None, 0u32);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()).take(8) {
        match key.as_ref() {
            "s" => site = value.trim().parse().unwrap_or(0),
            "u" => page = parse_page_url(&value),
            "a" => automation = value.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    match admit(&state, &ctx, site, page.as_ref(), automation).await {
        Gate::Record(visit) => answer(Some(visit.switch.mask_text)),
        Gate::Refuse | Gate::Foreign => answer(None),
    }
}

/// `POST /api/track/replay` — one batch of frames.
///
/// `{ s, u, v, a, q, f: [frame, …] }`: the site, the page URL as the tracker
/// masked it, the SDK version, the automation bitmask, the sequence number of
/// the first frame on this page, and the frames. `204` for everything except a
/// hostname that is not one of the site's own, which is `403`, as on
/// `/api/track`.
pub(super) async fn ingest(State(state): State<AppState>, req: Request) -> Response {
    let Some((ctx, body)) = split_request(req, MAX_REPLAY_BODY).await else {
        return no_content();
    };
    let Ok(batch) = serde_json::from_slice::<Batch<'_>>(&body) else {
        return no_content();
    };

    // A frame belongs to a page, and the page is what the path rules read.
    let Some(url) = batch.u.as_deref().and_then(parse_page_url) else {
        return no_content();
    };
    let visit = match admit(&state, &ctx, batch.s, Some(&url), batch.a).await {
        Gate::Record(visit) => visit,
        Gate::Refuse => return no_content(),
        Gate::Foreign => return forbidden(),
    };
    let site = &visit.site;

    let Some(session) = state
        .kv
        .session_for(site.site_id, &visit.visitor)
        .await
        .ok()
        .flatten()
        .and_then(|raw| identity::OpenVisit::parse(&raw, Utc::now().timestamp()))
        .map(|open| open.session)
    else {
        return no_content();
    };

    let frames = frames(&batch, Utc::now());
    if frames.is_empty() {
        return no_content();
    }
    let bytes: u64 = frames.iter().map(|f| f.data.len() as u64).sum();
    // A Valkey that cannot count lets the batch through, as the limiter does:
    // the cap bounds a runaway page, and the request cap still holds.
    let key = format!("mf:replay:bytes:{}:{session}", site.site_id);
    if let Ok(total) = state.kv.count(&key, bytes, SESSION_BYTES_TTL_SECS).await {
        if total > MAX_SESSION_BYTES {
            return no_content();
        }
    }

    for frame in frames {
        state.writer.push_replay(ReplayRow {
            site_id: site.site_id,
            session_id: session.clone(),
            timestamp: frame.at,
            seq: frame.seq,
            event_type: frame.kind,
            data: frame.data.to_string(),
        });
    }
    no_content()
}

/// The decision's answer. `None` is "do not record".
fn answer(mask_text: Option<bool>) -> Response {
    let body = json!({
        "data": {
            "record": mask_text.is_some(),
            "mask_text": mask_text.unwrap_or(false),
        }
    });
    let mut res = (StatusCode::OK, axum::Json(body)).into_response();
    put(res.headers_mut(), "access-control-allow-origin", "*");
    put(res.headers_mut(), "cache-control", "no-store");
    res
}

// ---------------------------------------------------------------------------
// The gates
// ---------------------------------------------------------------------------

/// A visit that may be recorded.
struct Visit {
    site: std::sync::Arc<SiteCtx>,
    switch: SiteReplay,
    visitor: String,
}

/// What the gates decided.
enum Gate {
    Record(Visit),
    /// Not recorded, for a reason the page is not told.
    Refuse,
    /// The hostname is not one of this site's, or the site does not exist.
    Foreign,
}

/// Every gate a recording passes, in the order `/api/track` checks a hit.
///
/// `page` is the page URL when the request carries one; without it the
/// hostname is the `Origin` (or `Referer`) header's, as for a hit.
async fn admit(
    state: &AppState,
    ctx: &RequestCtx,
    site_id: u32,
    page: Option<&Url>,
    automation: u32,
) -> Gate {
    let site_id = match u16::try_from(site_id) {
        Ok(id) if id > 0 => id,
        _ => return Gate::Foreign,
    };
    let site = match resolve_site(state, site_id).await {
        SiteLookup::Found(site) => site,
        SiteLookup::Unknown => return Gate::Foreign,
        SiteLookup::Unavailable => return Gate::Refuse,
    };
    let hostname = page
        .and_then(|u| u.host_str().map(normalise_host))
        .or_else(|| ctx.origin_host.clone());
    match hostname {
        Some(host) if check_origin(&site, &host) => {}
        _ => return Gate::Foreign,
    }
    // The site's own excluded paths, as `/api/track` applies them. The
    // tracker's `data-exclude` has already kept the recorder off those pages;
    // this is the server's half of the same rule.
    if let Some(url) = page {
        let pathname = url_norm::normalise_path(url.path(), site.trailing_slash);
        if site.excluded.iter().any(|g| glob_match(g, &pathname)) {
            return Gate::Refuse;
        }
    }

    let Some(switch) = switch_for(state, site_id).await.filter(|s| s.enabled) else {
        return Gate::Refuse;
    };
    if !ingest_guard::admit(state, site_id, &site.guard, Some(ctx.ip)) {
        return Gate::Refuse;
    }

    let salt = daily_salt(state, &site).await;
    let ip_hash = ip_digest(&salt, site_id, &ctx.ip_text);
    // Its own key, so a recording never spends the budget a page's hits use.
    if !allow(state, &format!("replay:{site_id}:{ip_hash}")).await {
        return Gate::Refuse;
    }
    if site.respect_dnt && ctx.do_not_track {
        return Gate::Refuse;
    }

    let visitor = identity::visitor_id(
        &salt,
        site_id,
        &identity::digest_address(ctx.ip),
        &ctx.user_agent,
    );
    // The decision `/api/track` files this visit's hits by, so a visit filed
    // as a bot is never recorded.
    let hit = BrowserHit {
        site_id,
        visitor: &visitor,
        location: &locate(state, ctx),
        automation,
        page: None,
        pageview: false,
    };
    if !classify_browser(state, ctx, &hit).await.is_human() {
        return Gate::Refuse;
    }
    if !in_sample(&visitor, switch.rate()) {
        return Gate::Refuse;
    }
    Gate::Record(Visit {
        site,
        switch,
        visitor,
    })
}

/// Is this visitor inside the site's replay sample?
///
/// Read from the visitor digest itself, so the answer holds for every page
/// the visitor opens today, agrees between the decision and every batch, and
/// is drawn again tomorrow when the salt rotates. Nothing is stored to make it.
fn in_sample(visitor: &str, rate: u8) -> bool {
    if rate >= 100 {
        return true;
    }
    visitor
        .get(..8)
        .and_then(|head| u32::from_str_radix(head, 16).ok())
        .is_some_and(|n| n % 100 < u32::from(rate))
}

// ---------------------------------------------------------------------------
// The switch
// ---------------------------------------------------------------------------

/// One cached switch. `None` records a site with no settings row: replay off.
struct CachedSwitch {
    until: Instant,
    switch: Option<SiteReplay>,
}

fn switches() -> &'static RwLock<HashMap<u16, CachedSwitch>> {
    static CACHE: OnceLock<RwLock<HashMap<u16, CachedSwitch>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// A site's replay switch, through the cache.
///
/// Only sites the site cache has already found reach here, so the map holds
/// real sites and nothing a stranger can fill. When Postgres cannot be asked,
/// the last answer stands; with no last answer, replay is off. Recording
/// nothing is the safe way to be wrong.
async fn switch_for(state: &AppState, site_id: u16) -> Option<SiteReplay> {
    let stale = match switches().read() {
        Ok(map) => match map.get(&site_id) {
            Some(entry) if entry.until > Instant::now() => return entry.switch.clone(),
            Some(entry) => Some(entry.switch.clone()),
            None => None,
        },
        Err(_) => None,
    };

    let fetched = tokio::time::timeout(
        SITE_LOOKUP_BUDGET,
        sites_model::get_replay_by_site_id(&state.pg, site_id),
    )
    .await;
    let switch = match fetched {
        Ok(Ok(row)) => row,
        _ => stale.flatten(),
    };
    if let Ok(mut map) = switches().write() {
        map.insert(
            site_id,
            CachedSwitch {
                until: Instant::now() + SWITCH_TTL,
                switch: switch.clone(),
            },
        );
    }
    switch
}

/// Drop a site's cached switch, so a change saved on this process applies to
/// the very next request.
pub(crate) fn forget(site_id: u16) {
    if let Ok(mut map) = switches().write() {
        map.remove(&site_id);
    }
}

// ---------------------------------------------------------------------------
// The batch
// ---------------------------------------------------------------------------

/// The body of `POST /api/track/replay`.
///
/// Frames are held as raw JSON and parsed one at a time, so one malformed
/// frame costs that frame and not the batch, and a full snapshot is stored as
/// the bytes it arrived as rather than parsed into a tree and written again.
#[derive(Debug, Deserialize)]
struct Batch<'a> {
    /// Site id.
    #[serde(default, deserialize_with = "flexible_u32")]
    s: u32,
    /// The page URL, masked in the browser by the tracker's own rules.
    #[serde(default)]
    u: Option<String>,
    /// The automation bitmask, `docs/CONTRACT.md` §4.
    #[serde(default, deserialize_with = "flexible_u32")]
    a: u32,
    /// The page's sequence number of the first frame in `f`.
    #[serde(default)]
    q: u64,
    /// The frames.
    #[serde(default, borrow)]
    f: Vec<&'a RawValue>,
}

/// One frame as it arrives: an rrweb event.
#[derive(Debug, Deserialize)]
struct WireFrame<'a> {
    #[serde(rename = "type")]
    kind: u8,
    timestamp: i64,
    #[serde(borrow)]
    data: &'a RawValue,
}

/// What an incremental frame's payload is, and nothing else of it.
#[derive(Debug, Deserialize)]
struct Incremental {
    source: Option<u64>,
}

/// One frame, checked and ready to write.
#[derive(Debug, PartialEq)]
struct Frame<'a> {
    at: DateTime<Utc>,
    seq: u32,
    kind: u8,
    data: &'a str,
}

/// The frames of a batch worth keeping, in the order the page recorded them.
///
/// `seq` is the frame's position on its page (`q` plus its index in `f`), so
/// two frames in one millisecond sort in the order they were made, and a frame
/// dropped here leaves a gap rather than renumbering the ones after it.
fn frames<'a>(batch: &Batch<'a>, now: DateTime<Utc>) -> Vec<Frame<'a>> {
    let mut kept = Vec::new();
    for (index, raw) in batch.f.iter().take(MAX_FRAMES_PER_BATCH).enumerate() {
        let Ok(frame) = serde_json::from_str::<WireFrame<'a>>(raw.get()) else {
            continue;
        };
        let data = frame.data.get();
        if !FRAME_TYPES.contains(&frame.kind)
            || !data.starts_with('{')
            || data.len() > MAX_FRAME_BYTES
        {
            continue;
        }
        if frame.kind == 3 {
            let source = serde_json::from_str::<Incremental>(data)
                .ok()
                .and_then(|i| i.source);
            if !source.is_some_and(|s| SOURCES.contains(&s)) {
                continue;
            }
        }
        let Some(at) = DateTime::<Utc>::from_timestamp_millis(frame.timestamp) else {
            continue;
        };
        if (at - now).abs() > MAX_CLOCK_SKEW {
            continue;
        }
        let seq = batch
            .q
            .saturating_add(index as u64)
            .min(u64::from(u32::MAX)) as u32;
        kept.push(Frame {
            at,
            seq,
            kind: frame.kind,
            data,
        });
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(body: &str) -> Batch<'_> {
        serde_json::from_str(body).expect("a batch")
    }

    const NOW_MS: i64 = 1_790_000_000_000;

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp_millis(NOW_MS).unwrap()
    }

    #[test]
    fn a_batch_keeps_the_frames_the_recorder_writes_in_order() {
        let body = format!(
            r#"{{"s":1,"u":"https://example.com/","q":7,"f":[
                {{"type":4,"timestamp":{t},"data":{{"href":"https://example.com/","width":1280,"height":720}}}},
                {{"type":2,"timestamp":{t},"data":{{"node":{{"type":0,"id":1,"childNodes":[]}},"initialOffset":{{"left":0,"top":0}}}}}},
                {{"type":3,"timestamp":{t},"data":{{"source":1,"positions":[{{"x":1,"y":2,"id":1,"timeOffset":-20}}]}}}}
            ]}}"#,
            t = NOW_MS
        );
        let b = batch(&body);
        let kept = frames(&b, now());
        assert_eq!(kept.len(), 3);
        assert_eq!(
            kept.iter().map(|f| (f.kind, f.seq)).collect::<Vec<_>>(),
            vec![(4, 7), (2, 8), (3, 9)]
        );
        // Stored as it arrived, not re-serialised.
        assert!(kept[0]
            .data
            .starts_with(r#"{"href":"https://example.com/""#));
        assert_eq!(kept[0].at, now());
    }

    #[test]
    fn a_frame_the_player_does_not_draw_is_dropped_and_leaves_a_gap() {
        let body = format!(
            r#"{{"s":1,"f":[
                {{"type":5,"timestamp":{t},"data":{{"tag":"custom"}}}},
                {{"type":3,"timestamp":{t},"data":{{"source":11,"payload":{{}}}}}},
                {{"type":3,"timestamp":{t},"data":{{"positions":[]}}}},
                {{"type":3,"timestamp":{t},"data":[1,2,3]}},
                {{"type":"x","timestamp":{t},"data":{{}}}},
                {{"type":3,"timestamp":{t},"data":{{"source":5,"id":4,"text":"***","masked":true}}}}
            ]}}"#,
            t = NOW_MS
        );
        let b = batch(&body);
        let kept = frames(&b, now());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].seq, 5, "the input keeps its place on the page");
    }

    #[test]
    fn a_frame_far_from_the_server_clock_is_dropped() {
        let hour = 3_600_000;
        let body = format!(
            r#"{{"s":1,"f":[
                {{"type":4,"timestamp":{old},"data":{{}}}},
                {{"type":4,"timestamp":{late},"data":{{}}}},
                {{"type":4,"timestamp":{near},"data":{{}}}},
                {{"type":4,"timestamp":-99999999999999999,"data":{{}}}}
            ]}}"#,
            old = NOW_MS - 2 * hour,
            late = NOW_MS + 2 * hour,
            near = NOW_MS - hour / 2,
        );
        let b = batch(&body);
        let kept = frames(&b, now());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].seq, 2);
    }

    #[test]
    fn a_batch_and_a_frame_are_bounded() {
        let one = format!(
            r#"{{"type":3,"timestamp":{NOW_MS},"data":{{"source":3,"id":1,"x":0,"y":0}}}}"#
        );
        let many = vec![one; MAX_FRAMES_PER_BATCH + 50].join(",");
        let body = format!(r#"{{"s":1,"f":[{many}]}}"#);
        let b = batch(&body);
        assert_eq!(frames(&b, now()).len(), MAX_FRAMES_PER_BATCH);

        let huge = "a".repeat(MAX_FRAME_BYTES);
        let body = format!(
            r#"{{"s":1,"f":[{{"type":2,"timestamp":{NOW_MS},"data":{{"node":"{huge}"}}}}]}}"#
        );
        let b = batch(&body);
        assert!(frames(&b, now()).is_empty());
    }

    #[test]
    fn the_sequence_never_wraps() {
        let body = format!(
            r#"{{"s":1,"q":{q},"f":[{{"type":4,"timestamp":{NOW_MS},"data":{{}}}},{{"type":4,"timestamp":{NOW_MS},"data":{{}}}}]}}"#,
            q = u64::from(u32::MAX)
        );
        let b = batch(&body);
        let kept = frames(&b, now());
        assert_eq!(
            kept.iter().map(|f| f.seq).collect::<Vec<_>>(),
            vec![u32::MAX, u32::MAX]
        );
    }

    #[test]
    fn a_string_site_id_and_missing_keys_still_parse() {
        let b = batch(r#"{"s":"12"}"#);
        assert_eq!(b.s, 12);
        assert!(b.f.is_empty());
        assert!(b.u.is_none());
    }

    #[test]
    fn the_sample_is_read_from_the_visitor_digest() {
        // Everyone at 100, whatever the digest.
        assert!(in_sample("not hex at all", 100));
        // 0x00000063 is 99: outside a 50% sample, inside a 100% one.
        assert!(!in_sample("00000063aaaaaaaa", 50));
        assert!(in_sample("00000031aaaaaaaa", 50));
        // A digest that cannot be read is outside every partial sample.
        assert!(!in_sample("zz", 50));

        let mut kept = 0;
        for i in 0..10_000u32 {
            let visitor = format!("{:08x}{:08x}", i.wrapping_mul(2_654_435_761), i);
            if in_sample(&visitor, 25) {
                kept += 1;
            }
        }
        assert!((2_300..2_700).contains(&kept), "{kept}");
    }

    #[test]
    fn the_decision_says_record_or_not_and_is_never_cached() {
        let yes = answer(Some(true));
        assert_eq!(yes.status(), StatusCode::OK);
        assert_eq!(yes.headers()["cache-control"], "no-store");
        assert_eq!(yes.headers()["access-control-allow-origin"], "*");
        assert_eq!(answer(None).status(), StatusCode::OK);
    }

    #[test]
    fn a_forgotten_switch_is_read_again() {
        let site = 65_000;
        switches().write().unwrap().insert(
            site,
            CachedSwitch {
                until: Instant::now() + SWITCH_TTL,
                switch: None,
            },
        );
        forget(site);
        assert!(!switches().read().unwrap().contains_key(&site));
    }
}
