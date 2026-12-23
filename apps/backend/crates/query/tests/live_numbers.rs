//! The counting rules the dashboard is read by, against a live ClickHouse.
//!
//! A chart and the totals beside it count the same thing for every audience, a
//! visit's channel is never the site itself, and a tab left open does not carry
//! the visit time.
//!
//! Opt in with
//! `MICAFORGE_TEST_CLICKHOUSE_URL=http://user:password@127.0.0.1:8123`
//! and `cargo test -p micaforge-query --test live_numbers -- --ignored`.

use chrono::{Duration, Utc};
use micaforge_core::{
    Audience, Compare, Dimension, Filter, FilterGroup, FilterNode, FilterOp, FilterValue,
    Granularity, Metric, QueryEnvelope, TimeRange,
};
use micaforge_query::stats;
use micaforge_store::ch::{AgentEventRow, EventRow};
use micaforge_store::Ch;

const SITE: u16 = 11;
const MINUTE_MS: u32 = 60_000;

fn hit(minutes_ago: i64, kind: &str, path: &str, visit: &str, channel: &str) -> EventRow {
    EventRow {
        site_id: SITE,
        timestamp: Utc::now() - Duration::minutes(minutes_ago),
        event_id: micaforge_core::new_id(),
        session_id: format!("s-{visit}"),
        visitor_id: format!("v-{visit}"),
        kind: kind.into(),
        hostname: "example.com".into(),
        pathname: path.into(),
        channel: channel.into(),
        ..EventRow::default()
    }
}

fn read_for(ms: u32, mut row: EventRow) -> EventRow {
    row.duration_ms = ms;
    row
}

fn fetch(minutes_ago: i64, agent: &str, host: &str) -> AgentEventRow {
    AgentEventRow {
        site_id: SITE,
        timestamp: Utc::now() - Duration::minutes(minutes_ago),
        agent_id: agent.into(),
        ip_hash: host.into(),
        hostname: "example.com".into(),
        pathname: "/docs".into(),
        ..AgentEventRow::default()
    }
}

async fn insert<T>(ch: &Ch, table: &str, rows: &[T])
where
    T: clickhouse::RowOwned + clickhouse::RowWrite + serde::Serialize + Send + Sync,
{
    let mut insert = ch.client().insert::<T>(table).await.expect("an insert");
    for row in rows {
        insert.write(row).await.expect("a row is written");
    }
    insert.end().await.expect("the insert commits");
}

#[tokio::test]
#[ignore = "needs a ClickHouse server"]
async fn the_numbers_agree_with_each_other() {
    let raw = std::env::var("MICAFORGE_TEST_CLICKHOUSE_URL")
        .expect("set MICAFORGE_TEST_CLICKHOUSE_URL to run this test");
    let url = url::Url::parse(&raw).expect("a URL");
    let base = format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str().expect("a host"),
        url.port().unwrap_or(8123)
    );
    let db = format!("mf_live_numbers_{}", std::process::id());
    let ch = Ch::connect(&base, &db, url.username(), url.password().unwrap_or("")).unwrap();
    ch.init_schema().await.expect("the schema is created");

    insert(
        &ch,
        "events",
        &[
            // Two pages from a search engine, a minute on each.
            hit(50, "pageview", "/docs", "search", "search"),
            read_for(
                MINUTE_MS,
                hit(49, "engagement", "/docs", "search", "search"),
            ),
            hit(49, "pageview", "/pricing", "search", "internal"),
            read_for(
                MINUTE_MS,
                hit(48, "engagement", "/pricing", "search", "internal"),
            ),
            // A script on the home page sent this visitor to a language page.
            hit(40, "pageview", "/ru", "redirected", "internal"),
            read_for(
                3 * MINUTE_MS,
                hit(39, "engagement", "/ru", "redirected", "internal"),
            ),
            // A tab left on a second monitor for a day.
            hit(30, "pageview", "/docs", "idle", "direct"),
            read_for(
                24 * 60 * MINUTE_MS,
                hit(29, "engagement", "/docs", "idle", "direct"),
            ),
            // A browser that closed without a last report.
            hit(20, "pageview", "/docs", "silent", "direct"),
        ],
    )
    .await;
    insert(
        &ch,
        "agent_events",
        &[
            fetch(45, "gptbot", "h1"),
            fetch(44, "gptbot", "h2"),
            fetch(43, "claudebot", "h3"),
        ],
    )
    .await;

    let end = Utc::now() + Duration::minutes(1);
    let env = QueryEnvelope {
        site: SITE,
        range: TimeRange::new(end - Duration::hours(2), end, chrono_tz::UTC),
        compare: Compare::None,
        // One bucket for the whole window, so a distinct count over the bucket
        // is the distinct count over the period.
        granularity: Granularity::Month,
        filters: None,
        audience: Audience::Human,
        limit: 100,
        page: 1,
    };

    // The chart and the totals count the same people, the same crawlers, or
    // the same sum of both.
    for (audience, expected) in [
        (Audience::Human, (4, 4, 5)),
        (Audience::Agent, (2, 3, 3)),
        (Audience::All, (6, 7, 8)),
    ] {
        let mut e = env.clone();
        e.audience = audience;
        let o = stats::overview(&ch, &e).await.expect("an overview reads");
        assert_eq!(
            (o.visitors, o.sessions, o.pageviews),
            expected,
            "{audience:?}"
        );
        for (metric, total) in [
            (Metric::Visitors, o.visitors),
            (Metric::Sessions, o.sessions),
            (Metric::Pageviews, o.pageviews),
        ] {
            let s = stats::timeseries(&ch, &e, metric, None)
                .await
                .expect("a series reads");
            let sum: f64 = s.buckets.iter().filter_map(|b| b.v).sum();
            // The window can straddle the turn of a month; nobody is in both.
            assert_eq!(sum, total as f64, "{audience:?} {metric}");
        }
        for metric in [
            Metric::BounceRate,
            Metric::AvgDuration,
            Metric::MedianDuration,
        ] {
            let s = stats::timeseries(&ch, &e, metric, None)
                .await
                .expect("a series reads");
            assert_eq!(
                s.buckets.is_empty(),
                audience != Audience::Human,
                "{audience:?} {metric}"
            );
        }
    }

    // Every hour of the window is on the axis, the quiet ones too.
    let mut hourly = env.clone();
    hourly.granularity = Granularity::Hour;
    hourly.range = TimeRange::new(end - Duration::hours(6), end, chrono_tz::UTC);
    let s = stats::timeseries(&ch, &hourly, Metric::Pageviews, None)
        .await
        .expect("a series reads");
    assert!(s.buckets.len() >= 6, "{s:?}");
    assert_eq!(s.buckets[0].v, Some(0.0));
    let s = stats::timeseries(&ch, &hourly, Metric::BounceRate, None)
        .await
        .expect("a series reads");
    assert_eq!(s.buckets[0].v, None, "no visits have no bounce rate");

    // Visits of 2, 3 and 30 minutes, the last held to the limit, and one that
    // reported no time.
    let o = stats::overview(&ch, &env).await.expect("an overview reads");
    assert_eq!(o.median_duration_s, Some(180.0));
    assert_eq!(o.avg_duration_s, Some(525.0));

    // A visit that starts on the site's own link has no known source.
    let channels = stats::breakdown(&ch, &env, &Dimension::Channel, &[Metric::Visitors])
        .await
        .expect("a channel breakdown reads");
    let found: Vec<(&str, u64)> = channels
        .iter()
        .map(|r| (r.key.as_str(), r.visitors))
        .collect();
    assert_eq!(found, [("direct", 3), ("search", 1)]);
    let tree = stats::sources(&ch, &env).await.expect("sources read");
    assert!(tree.channels.iter().all(|c| c.channel != "internal"));

    let mut direct = env.clone();
    direct.filters = Some(FilterGroup::and(vec![FilterNode::Leaf(Filter::new(
        Dimension::Channel,
        FilterOp::Is,
        FilterValue::One("direct".into()),
    ))]));
    let o = stats::overview(&ch, &direct)
        .await
        .expect("a filtered overview reads");
    assert_eq!((o.visitors, o.pageviews), (3, 3));

    // Time on a page is read per visit: one minute and the 30-minute limit.
    let pages = stats::pages(&ch, &env).await.expect("pages read");
    let docs = pages
        .iter()
        .find(|p| p.path == "/docs")
        .expect("a /docs row");
    assert_eq!(docs.pageviews, 3);
    assert!(
        docs.median_time_s == 60.0 || docs.median_time_s == 1800.0,
        "{docs:?}"
    );
    let ru = pages.iter().find(|p| p.path == "/ru").expect("a /ru row");
    assert_eq!(ru.median_time_s, 180.0);

    let list = stats::sessions(&ch, &env).await.expect("sessions read");
    let redirected = list
        .rows
        .iter()
        .find(|s| s.id == "s-redirected")
        .expect("the redirected visit");
    assert_eq!(redirected.channel, "direct");

    ch.exec(&format!("DROP DATABASE {db}")).await.unwrap();
}
