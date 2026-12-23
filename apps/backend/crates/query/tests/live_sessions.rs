//! Which sessions count, against a live ClickHouse.
//!
//! A session counts when it holds a hit other than a page report
//! (`engagement`, `web_vitals`). Rows stored before ingest joined page reports
//! to their page's session hold sessions of page reports alone; every report
//! here must leave them out and agree on the rest.
//!
//! Opt in with
//! `MICAFORGE_TEST_CLICKHOUSE_URL=http://user:password@127.0.0.1:8123`
//! and `cargo test -p micaforge-query --test live_sessions -- --ignored`.

use chrono::{Duration, Utc};
use micaforge_core::{Audience, Compare, Dimension, Granularity, Metric, QueryEnvelope, TimeRange};
use micaforge_query::stats::{self, ReportSpec};
use micaforge_store::ch::EventRow;
use micaforge_store::Ch;

const SITE: u16 = 9;

fn event(minutes_ago: i64, kind: &str, path: &str, visitor: &str, session: &str) -> EventRow {
    EventRow {
        site_id: SITE,
        timestamp: Utc::now() - Duration::minutes(minutes_ago),
        event_id: micaforge_core::new_id(),
        session_id: session.into(),
        visitor_id: visitor.into(),
        kind: kind.into(),
        hostname: "example.com".into(),
        pathname: path.into(),
        channel: "answer_engine".into(),
        source: "chatgpt".into(),
        ..EventRow::default()
    }
}

#[tokio::test]
#[ignore = "needs a ClickHouse server"]
async fn a_session_of_page_reports_counts_nowhere() {
    let raw = std::env::var("MICAFORGE_TEST_CLICKHOUSE_URL")
        .expect("set MICAFORGE_TEST_CLICKHOUSE_URL to run this test");
    let url = url::Url::parse(&raw).expect("a URL");
    let base = format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str().expect("a host"),
        url.port().unwrap_or(8123)
    );
    let db = format!("mf_live_sessions_{}", std::process::id());
    let ch = Ch::connect(&base, &db, url.username(), url.password().unwrap_or("")).unwrap();
    ch.init_schema().await.expect("the schema is created");

    let events = vec![
        // Two pages: not a bounce.
        event(50, "pageview", "/a", "v1", "s1"),
        event(49, "pageview", "/b", "v1", "s1"),
        event(48, "engagement", "/b", "v1", "s1"),
        // One page: a bounce.
        event(40, "pageview", "/a", "v2", "s2"),
        // The tab of s1 left open: page reports alone, a session of their own,
        // by a visitor with nothing else in the window.
        event(10, "engagement", "/b", "v3", "s3"),
        event(9, "web_vitals", "/b", "v3", "s3"),
    ];
    let mut insert = ch
        .client()
        .insert::<EventRow>("events")
        .await
        .expect("an insert");
    for row in &events {
        insert.write(row).await.expect("a row is written");
    }
    insert.end().await.expect("the insert commits");

    let end = Utc::now() + Duration::minutes(1);
    let env = QueryEnvelope {
        site: SITE,
        range: TimeRange::new(end - Duration::hours(2), end, chrono_tz::UTC),
        compare: Compare::None,
        granularity: Granularity::Hour,
        filters: None,
        audience: Audience::Human,
        limit: 100,
        page: 1,
    };

    let o = stats::overview(&ch, &env).await.expect("overview reads");
    assert_eq!((o.visitors, o.sessions, o.pageviews), (2, 2, 3));
    assert_eq!(o.bounce_rate, Some(50.0));
    assert_eq!(o.views_per_session, Some(1.5));

    let mut all = env.clone();
    all.audience = Audience::All;
    let o = stats::overview(&ch, &all)
        .await
        .expect("union overview reads");
    assert_eq!((o.visitors, o.sessions), (2, 2));

    for metric in [Metric::Sessions, Metric::Visitors] {
        let series = stats::timeseries(&ch, &env, metric, None)
            .await
            .expect("a series reads");
        let sum: f64 = series.buckets.iter().filter_map(|b| b.v).sum();
        assert!(sum <= 2.0, "{metric}: {series:?}");
    }

    let rows = stats::breakdown(&ch, &env, &Dimension::Pathname, &[Metric::Sessions])
        .await
        .expect("a breakdown reads");
    let b = rows.iter().find(|r| r.key == "/b").expect("a /b row");
    assert_eq!(b.sessions, 1);

    let pages = stats::pages(&ch, &env).await.expect("pages read");
    let b = pages.iter().find(|p| p.path == "/b").expect("a /b page");
    assert_eq!((b.entries, b.exits), (0, 1));

    let list = stats::sessions(&ch, &env).await.expect("sessions read");
    assert_eq!(list.total, 2);
    assert_eq!(list.rows.len(), 2);
    let visitors = stats::visitors(&ch, &env).await.expect("visitors read");
    assert_eq!((visitors.total, visitors.rows.len()), (2, 2));

    for audience in [Audience::Human, Audience::All] {
        let mut e = env.clone();
        e.audience = audience;
        let spec = ReportSpec {
            dimensions: Vec::new(),
            metrics: vec![Metric::Sessions, Metric::Visitors],
            having: Vec::new(),
            order_by: Vec::new(),
            limit: 10,
            offset: 0,
            totals: false,
        };
        let r = stats::report(&ch, &e, &spec, None)
            .await
            .expect("a report reads");
        assert_eq!(
            r.rows[0].metrics,
            vec![Some(2.0), Some(2.0)],
            "{audience:?}"
        );
    }

    let gap = micaforge_query::gap::summary(&ch, &env)
        .await
        .expect("the gap reads");
    assert_eq!(gap.answer_arrivals, 2);

    ch.exec(&format!("DROP DATABASE {db}")).await.unwrap();
}
