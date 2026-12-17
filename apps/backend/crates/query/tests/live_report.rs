//! The multi-dimension report, the funnel timings and breakdown, the wider
//! realtime view and the data catalog, against a live ClickHouse.
//!
//! Their unit tests check the statements' shape and parameter order. This
//! checks that ClickHouse accepts them (`count() OVER ()`, key tuples in an
//! `IN`, `arrayFirst` over a chain of aliases, `LIMIT … BY`, a parallel
//! `ARRAY JOIN`) and that the numbers are the ones the seeded rows imply. It
//! builds the real schema in a throwaway database and drops it at the end.
//!
//! Opt in with
//! `MICAFORGE_TEST_CLICKHOUSE_URL=http://user:password@127.0.0.1:8123`
//! and `cargo test -p micaforge-query --test live_report -- --ignored`.

use chrono::{Duration, Utc};
use micaforge_core::{Audience, Compare, Dimension, Granularity, Metric, QueryEnvelope, TimeRange};
use micaforge_query::stats::{
    self, FunnelStepDef, GoalDef, MetricFilter, MetricOp, OrderKey, ReportOrder, ReportSpec,
};
use micaforge_store::ch::{AgentEventRow, EventRow};
use micaforge_store::Ch;

const SITE: u16 = 9;

/// Who a seeded hit belongs to.
struct Visit {
    visitor: &'static str,
    session: &'static str,
    channel: &'static str,
    country: [u8; 2],
}

/// The comparison window's one visit.
const V0: Visit = Visit {
    visitor: "v0",
    session: "s0",
    channel: "search",
    country: *b"PT",
};
/// Two pages and a signup, from search.
const V1: Visit = Visit {
    visitor: "v1",
    session: "s1",
    channel: "search",
    country: *b"PT",
};
/// One tagged page, from search, in the US.
const V2: Visit = Visit {
    visitor: "v2",
    session: "s2",
    channel: "search",
    country: *b"US",
};
/// One page and a signup, from an answer engine.
const V3: Visit = Visit {
    visitor: "v3",
    session: "s3",
    channel: "answer_engine",
    country: *b"PT",
};
/// A recent purchase, direct.
const V4: Visit = Visit {
    visitor: "v4",
    session: "s4",
    channel: "direct",
    country: *b"PT",
};

fn hit(minutes_ago: i64, kind: &str, name: &str, path: &str, visit: &Visit) -> EventRow {
    EventRow {
        site_id: SITE,
        timestamp: Utc::now() - Duration::minutes(minutes_ago),
        event_id: micaforge_core::new_id(),
        session_id: visit.session.into(),
        visitor_id: visit.visitor.into(),
        kind: kind.into(),
        event_name: name.into(),
        hostname: "example.com".into(),
        pathname: path.into(),
        channel: visit.channel.into(),
        country: visit.country,
        ..EventRow::default()
    }
}

fn fetch(minutes_ago: i64, agent: &str, operator: &str, path: &str, ip: &str) -> AgentEventRow {
    AgentEventRow {
        site_id: SITE,
        timestamp: Utc::now() - Duration::minutes(minutes_ago),
        agent_id: agent.into(),
        operator: operator.into(),
        purpose: "training".into(),
        hostname: "example.com".into(),
        pathname: path.into(),
        status: 200,
        bytes: 1_000,
        country: *b"US",
        ip_hash: ip.into(),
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

fn spec(dims: &[&str], metrics: &[Metric]) -> ReportSpec {
    ReportSpec {
        dimensions: dims.iter().map(|d| Dimension::parse(d).unwrap()).collect(),
        metrics: metrics.to_vec(),
        having: Vec::new(),
        order_by: Vec::new(),
        limit: 100,
        offset: 0,
        totals: false,
    }
}

fn row<'a>(report: &'a stats::Report, keys: &[&str]) -> &'a stats::ReportRow {
    report
        .rows
        .iter()
        .find(|r| r.dimensions == keys)
        .unwrap_or_else(|| panic!("no row {keys:?} in {:?}", report.rows))
}

#[tokio::test]
#[ignore = "needs a ClickHouse server"]
async fn the_report_funnel_realtime_and_catalog_read_a_live_store() {
    let raw = std::env::var("MICAFORGE_TEST_CLICKHOUSE_URL")
        .expect("set MICAFORGE_TEST_CLICKHOUSE_URL to run this test");
    let url = url::Url::parse(&raw).expect("a URL");
    let base = format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str().expect("a host"),
        url.port().unwrap_or(8123)
    );
    let db = format!("mf_live_report_{}", std::process::id());
    let ch = Ch::connect(&base, &db, url.username(), url.password().unwrap_or("")).unwrap();
    ch.init_schema().await.expect("the schema is created");

    let mut signup_pro = hit(58, "custom", "signup", "/b", &V1);
    signup_pro.props = r#"{"plan":"pro"}"#.into();
    let mut signup_free = hit(39, "custom", "signup", "/a", &V3);
    signup_free.props = r#"{"plan":"free"}"#.into();
    signup_free.flags = vec![("new-nav".into(), "on".into())];
    let mut tagged = hit(50, "pageview", "", "/a", &V2);
    tagged.utm_source = "newsletter".into();
    tagged.utm_campaign = "launch".into();
    let mut purchase = hit(9, "custom", "purchase", "/pricing", &V4);
    purchase.revenue = Some(micaforge_store::ch::decimal64_4(49.5));
    insert(
        &ch,
        "events",
        &[
            // The comparison window: three hours ago.
            hit(180, "pageview", "", "/a", &V0),
            hit(60, "pageview", "", "/a", &V1),
            hit(59, "pageview", "", "/b", &V1),
            signup_pro,
            tagged,
            hit(40, "pageview", "", "/a", &V3),
            signup_free,
            hit(10, "pageview", "", "/pricing", &V4),
            purchase,
        ],
    )
    .await;
    insert(
        &ch,
        "agent_events",
        &[
            fetch(20, "gptbot", "openai", "/a", "h1"),
            fetch(15, "gptbot", "openai", "/a", "h2"),
            fetch(3, "claudebot", "anthropic", "/b", "h3"),
        ],
    )
    .await;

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

    // Two dimensions, a comparison and totals.
    let mut compared = env.clone();
    compared.compare = Compare::Previous;
    let mut s = spec(
        &["channel", "country"],
        &[Metric::Visitors, Metric::Pageviews, Metric::BounceRate],
    );
    s.totals = true;
    let report = stats::report(&ch, &compared, &s, None)
        .await
        .expect("a two-dimension report reads");
    assert_eq!(report.dimensions, ["channel", "country"]);
    assert_eq!(report.row_count, 4);
    let search_pt = row(&report, &["search", "PT"]);
    assert_eq!(search_pt.metrics, vec![Some(1.0), Some(2.0), Some(0.0)]);
    assert_eq!(
        search_pt.previous.as_ref().expect("a comparison")[..2],
        [Some(1.0), Some(1.0)]
    );
    let search_us = row(&report, &["search", "US"]);
    assert_eq!(search_us.metrics[2], Some(100.0));
    assert_eq!(
        search_us.previous.as_ref().expect("a comparison"),
        &vec![Some(0.0), Some(0.0), None],
        "an absent combination is zero counts and no rate"
    );
    let totals = report.totals.as_ref().expect("totals");
    assert_eq!(totals[..2], [Some(4.0), Some(5.0)]);
    assert_eq!(
        report.previous_totals.as_ref().expect("previous totals")[0],
        Some(1.0)
    );

    // Having, ordering by a dimension, and an offset.
    let mut s = spec(
        &["channel", "country"],
        &[Metric::Visitors, Metric::Pageviews],
    );
    s.having = vec![MetricFilter {
        metric: Metric::Pageviews,
        op: MetricOp::Gt,
        value: 1.0,
    }];
    let report = stats::report(&ch, &env, &s, None)
        .await
        .expect("having reads");
    assert_eq!(report.row_count, 1);
    assert_eq!(report.rows[0].dimensions, ["search", "PT"]);

    let mut s = spec(&["channel", "country"], &[Metric::Visitors]);
    s.order_by = vec![ReportOrder {
        key: OrderKey::Dimension(Dimension::Channel),
        desc: false,
    }];
    s.limit = 2;
    s.offset = 1;
    let report = stats::report(&ch, &env, &s, None)
        .await
        .expect("a page reads");
    assert_eq!(report.row_count, 4);
    let keys: Vec<&[String]> = report.rows.iter().map(|r| &r.dimensions[..]).collect();
    assert_eq!(
        keys,
        [
            &["direct".to_string(), "PT".to_string()][..],
            &["search".to_string(), "PT".to_string()][..]
        ]
    );
    s.offset = 10;
    let past = stats::report(&ch, &env, &s, None)
        .await
        .expect("past the end reads");
    assert!(past.rows.is_empty());
    assert_eq!(past.row_count, 4, "the count survives an empty page");

    // A goal, the events and revenue metrics, answer arrivals.
    let goal = GoalDef::parse(
        "g1",
        "Signed up",
        "event",
        r#"[{"dimension":"event_name","op":"is","value":"signup"}]"#,
        0,
    )
    .unwrap();
    let s = spec(
        &["channel"],
        &[
            Metric::Visitors,
            Metric::Conversions,
            Metric::ConversionRate,
        ],
    );
    let report = stats::report(&ch, &env, &s, Some(&goal))
        .await
        .expect("a goal report reads");
    assert_eq!(
        row(&report, &["search"]).metrics,
        vec![Some(2.0), Some(1.0), Some(50.0)]
    );
    assert_eq!(row(&report, &["answer_engine"]).metrics[1], Some(1.0));
    assert_eq!(row(&report, &["direct"]).metrics[1], Some(0.0));

    let s = spec(
        &[],
        &[Metric::Events, Metric::Revenue, Metric::AnswerArrivals],
    );
    let report = stats::report(&ch, &env, &s, None)
        .await
        .expect("totals-only reads");
    assert_eq!(report.rows.len(), 1);
    assert_eq!(
        report.rows[0].metrics,
        vec![Some(8.0), Some(49.5), Some(1.0)]
    );

    // The agent trace and the union.
    let mut agents = env.clone();
    agents.audience = Audience::Agent;
    let s = spec(
        &["agent_id", "pathname"],
        &[Metric::AgentFetches, Metric::UniqueAgents, Metric::Sessions],
    );
    let report = stats::report(&ch, &agents, &s, None)
        .await
        .expect("an agent report reads");
    assert_eq!(
        row(&report, &["gptbot", "/a"]).metrics,
        vec![Some(2.0), Some(1.0), Some(2.0)]
    );
    assert_eq!(
        report.rows[0].dimensions,
        ["gptbot", "/a"],
        "ranked by fetches"
    );

    let mut everyone = env.clone();
    everyone.audience = Audience::All;
    let s = spec(
        &["pathname"],
        &[Metric::Visitors, Metric::Pageviews, Metric::AgentFetches],
    );
    let report = stats::report(&ch, &everyone, &s, None)
        .await
        .expect("a union report reads");
    assert_eq!(
        row(&report, &["/a"]).metrics,
        vec![Some(4.0), Some(5.0), Some(2.0)]
    );

    // The funnel, with the time between steps, and split by country.
    let steps = [
        FunnelStepDef::adhoc(0, None, Some("/a"), None, None).unwrap(),
        FunnelStepDef::adhoc(1, None, None, Some("signup"), None).unwrap(),
    ];
    let funnel = stats::funnel(&ch, &env, &steps, 24)
        .await
        .expect("a funnel reads");
    assert_eq!(funnel.total_entered, 3);
    assert_eq!(funnel.completed, 2);
    assert_eq!(funnel.steps[1].drop_off, 1);
    assert_eq!(funnel.steps[0].median_s_from_previous, None);
    let median = funnel.steps[1]
        .median_s_from_previous
        .expect("a median for step two");
    assert!((60.0..=120.0).contains(&median), "median {median}");

    let split = stats::funnel_breakdown(&ch, &env, &steps, 24, &Dimension::Country, 10)
        .await
        .expect("a funnel breakdown reads");
    assert_eq!(split[0].key, "PT");
    assert_eq!((split[0].entered, split[0].completed), (2, 2));
    assert_eq!(split[0].steps, vec![2, 2]);
    assert_eq!(split[0].conversion_rate, 100.0);
    let us_row = split.iter().find(|r| r.key == "US").expect("US entered");
    assert_eq!((us_row.entered, us_row.completed), (1, 0));
    assert!(
        stats::funnel_breakdown(&ch, &env, &steps, 24, &Dimension::Operator, 10)
            .await
            .is_err(),
        "an agent dimension is refused"
    );

    // The realtime view over half an hour.
    let live = stats::realtime_over(&ch, &env, 30)
        .await
        .expect("realtime reads");
    assert_eq!(live.window_minutes, 30);
    assert_eq!(live.visitors_in_window, 1);
    assert_eq!(live.agent_fetches_in_window, 3);
    assert_eq!(live.top_countries[0].key, "PT");
    assert_eq!(live.top_agents[0].agent_id, "gptbot");
    assert_eq!(live.top_agents[0].operator, "openai");
    assert_eq!(live.top_agents[0].fetches, 2);
    assert_eq!(live.top_agents[0].top_path, "/a");
    assert!(live.top_agents[0].last_seen > 0);
    let five = stats::realtime(&ch, &env)
        .await
        .expect("the five-minute view reads");
    assert_eq!(five.window_minutes, 5);
    assert_eq!(five.agent_fetches_in_window, 1);

    // The catalog.
    let catalog = stats::catalog(&ch, &env, 20)
        .await
        .expect("the catalog reads");
    assert!(catalog.first_seen.is_some() && catalog.last_seen.is_some());
    assert!(
        catalog.first_seen < Some(env.range.start),
        "first_seen ignores the window"
    );
    assert_eq!(catalog.events, 8);
    assert_eq!(catalog.agent_fetches, 3);
    let names: Vec<(&str, u64)> = catalog
        .event_names
        .iter()
        .map(|n| (n.name.as_str(), n.count))
        .collect();
    assert_eq!(names, [("signup", 2), ("purchase", 1)]);
    assert_eq!(catalog.props[0].key, "plan");
    assert_eq!((catalog.props[0].events, catalog.props[0].values), (2, 2));
    assert_eq!(catalog.props[0].top_values.len(), 2);
    assert_eq!(catalog.flags[0].name, "new-nav");
    assert_eq!(catalog.utm.source[0].name, "newsletter");
    assert_eq!(catalog.utm.campaign[0].name, "launch");
    assert!(catalog.utm.medium.is_empty());
    assert_eq!(catalog.hostnames[0].name, "example.com");
    assert_eq!(catalog.agents[0].name, "gptbot");
    assert_eq!(catalog.agents[0].count, 2);

    ch.client()
        .query(&format!("DROP DATABASE IF EXISTS {db}"))
        .execute()
        .await
        .expect("the throwaway database is dropped");
}

/// The agent `format` dimension's expression against ClickHouse: every path
/// lands in the bucket the contract names, and a content type decides only
/// where the path does not.
#[tokio::test]
#[ignore = "needs a ClickHouse server"]
async fn agent_fetches_group_by_format() {
    let raw = std::env::var("MICAFORGE_TEST_CLICKHOUSE_URL")
        .expect("set MICAFORGE_TEST_CLICKHOUSE_URL to run this test");
    let url = url::Url::parse(&raw).expect("a URL");
    let base = format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str().expect("a host"),
        url.port().unwrap_or(8123)
    );
    let db = format!("mf_live_format_{}", std::process::id());
    let ch = Ch::connect(&base, &db, url.username(), url.password().unwrap_or("")).unwrap();
    ch.init_schema().await.expect("the schema is created");

    let paths = [
        ("/", "", "html"),
        ("/docs/intro", "", "html"),
        ("/docs/page.html", "", "html"),
        ("/docs/intro.md", "", "markdown"),
        ("/docs/intro", "text/markdown; charset=utf-8", "markdown"),
        ("/llms.txt", "", "llms_txt"),
        ("/docs/llms-full.txt", "", "llms_txt"),
        ("/robots.txt", "", "robots_txt"),
        ("/sitemap.xml", "", "sitemap"),
        ("/sitemap-0.xml.gz", "", "sitemap"),
        ("/feed.xml", "", "feed"),
        ("/blog/rss/", "", "feed"),
        ("/api/data.json", "", "json"),
        ("/logo.png", "", "other"),
    ];
    let rows: Vec<AgentEventRow> = paths
        .iter()
        .enumerate()
        .map(|(i, (path, content_type, _))| {
            let mut row = fetch(10 + i as i64, "gptbot", "openai", path, "ip");
            row.content_type = (*content_type).into();
            row
        })
        .collect();
    insert(&ch, "agent_events", &rows).await;

    let end = Utc::now() + Duration::minutes(1);
    let env = QueryEnvelope {
        site: SITE,
        range: TimeRange::new(end - Duration::hours(2), end, chrono_tz::UTC),
        compare: Compare::None,
        granularity: Granularity::Hour,
        filters: None,
        audience: Audience::Agent,
        limit: 100,
        page: 1,
    };
    let breakdown =
        micaforge_query::agents_q::breakdown(&ch, &env, &Dimension::parse("format").unwrap())
            .await
            .expect("the format breakdown reads");
    let count = |key: &str| {
        breakdown
            .iter()
            .find(|r| r.key == key)
            .map(|r| r.fetches)
            .unwrap_or(0)
    };
    for format in micaforge_core::AGENT_FORMATS {
        let want = paths.iter().filter(|(_, _, f)| *f == format).count() as u64;
        assert_eq!(count(format), want, "{format}");
    }
    let html = breakdown.iter().find(|r| r.key == "html").unwrap();
    assert_eq!(html.label, "HTML pages");

    // The same expression filters.
    let mut only_markdown = env.clone();
    only_markdown.filters = Some(micaforge_core::FilterGroup::and(vec![
        micaforge_core::FilterNode::Leaf(micaforge_core::Filter::new(
            Dimension::parse("format").unwrap(),
            micaforge_core::FilterOp::Is,
            micaforge_core::FilterValue::One("markdown".into()),
        )),
    ]));
    let overview = micaforge_query::agents_q::overview(&ch, &only_markdown)
        .await
        .expect("a filtered overview reads");
    assert_eq!(overview.fetches, 2);

    ch.client()
        .query(&format!("DROP DATABASE IF EXISTS {db}"))
        .execute()
        .await
        .expect("the throwaway database is dropped");
}
