//! The boot that rebuilds `sessions_mv` from the shape before the `visit`
//! tuple. Opt in with
//! `MICAFORGE_TEST_CLICKHOUSE_URL=http://user:password@127.0.0.1:8123` and
//! `cargo test -p micaforge-store --test sessions_rebuild_live -- --ignored`.

use clickhouse::Row;
use micaforge_store::ch::Ch;
use serde::Deserialize;

const DB: &str = "mf_sessions_rebuild_test";

/// The rollup as builds before the `visit` tuple created it.
const OLD_TABLE: &str = "CREATE TABLE mf_sessions_rebuild_test.sessions_mv (
      site_id UInt16,
      session_id String,
      started SimpleAggregateFunction(min, DateTime64(3)),
      ended SimpleAggregateFunction(max, DateTime64(3)),
      visitor_id SimpleAggregateFunction(any, String),
      identified_id SimpleAggregateFunction(anyLast, String),
      pageviews SimpleAggregateFunction(sum, UInt64),
      events SimpleAggregateFunction(sum, UInt64),
      entry_path SimpleAggregateFunction(any, String),
      exit_path SimpleAggregateFunction(anyLast, String),
      hostname SimpleAggregateFunction(any, String),
      channel SimpleAggregateFunction(any, String),
      source SimpleAggregateFunction(any, String),
      referrer_host SimpleAggregateFunction(any, String),
      utm_source SimpleAggregateFunction(any, String),
      utm_medium SimpleAggregateFunction(any, String),
      utm_campaign SimpleAggregateFunction(any, String),
      country SimpleAggregateFunction(any, String),
      region SimpleAggregateFunction(any, String),
      city SimpleAggregateFunction(any, String),
      device_type SimpleAggregateFunction(any, String),
      browser SimpleAggregateFunction(any, String),
      os SimpleAggregateFunction(any, String),
      language SimpleAggregateFunction(any, String),
      is_datacenter SimpleAggregateFunction(max, UInt8),
      duration_ms SimpleAggregateFunction(sum, UInt64),
      scroll_pct SimpleAggregateFunction(max, UInt8),
      revenue SimpleAggregateFunction(max, Decimal64(4)),
      experiment SimpleAggregateFunction(any, String),
      variant SimpleAggregateFunction(any, String),
      timestamp DateTime64(3) ALIAS toDateTime64(started, 3)
) ENGINE = AggregatingMergeTree PARTITION BY toYYYYMM(started) ORDER BY (site_id, session_id)";

/// The view those builds fed it with: `any` for how the visit arrived.
const OLD_VIEW: &str = "CREATE MATERIALIZED VIEW mf_sessions_rebuild_test.sessions_mv_from_events
TO mf_sessions_rebuild_test.sessions_mv AS SELECT site_id, session_id,
  min(timestamp) AS started, max(timestamp) AS ended, any(visitor_id) AS visitor_id,
  argMax(identified_id, timestamp) AS identified_id, countIf(kind = 'pageview') AS pageviews,
  count() AS events, argMin(pathname, timestamp) AS entry_path,
  argMax(pathname, timestamp) AS exit_path, any(hostname) AS hostname,
  any(toString(channel)) AS channel, any(toString(source)) AS source,
  any(referrer_host) AS referrer_host, any(utm_source) AS utm_source,
  any(utm_medium) AS utm_medium, any(utm_campaign) AS utm_campaign,
  any(trimBoth(toString(country))) AS country, any(toString(region)) AS region,
  any(city) AS city, any(toString(device_type)) AS device_type,
  any(toString(browser)) AS browser, any(toString(os)) AS os,
  any(toString(language)) AS language, max(is_datacenter) AS is_datacenter,
  sum(toUInt64(duration_ms)) AS duration_ms, max(scroll_pct) AS scroll_pct,
  max(ifNull(revenue, toDecimal64(0, 4))) AS revenue,
  any(toString(experiment)) AS experiment, any(toString(variant)) AS variant
FROM mf_sessions_rebuild_test.events GROUP BY site_id, session_id";

#[derive(Debug, Row, Deserialize)]
struct Visit {
    session_id: String,
    channel: String,
    source: String,
    pageviews: u64,
    counts: u8,
}

fn connect(db: &str) -> Ch {
    let raw = std::env::var("MICAFORGE_TEST_CLICKHOUSE_URL")
        .expect("set MICAFORGE_TEST_CLICKHOUSE_URL to run this test");
    let url = url::Url::parse(&raw).expect("a URL");
    let base = format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str().unwrap(),
        url.port().unwrap_or(8123)
    );
    Ch::connect(&base, db, url.username(), url.password().unwrap_or("")).unwrap()
}

/// One event row, as an `INSERT` value list.
fn hit(at: &str, session: &str, kind: &str, channel: &str, source: &str) -> String {
    format!(
        "(1, '{at}', generateUUIDv4(), '{session}', 'v', '{kind}', 'example.com', '/', \
         '{channel}', '{source}')"
    )
}

async fn insert(ch: &Ch, rows: &[String]) {
    ch.exec(&format!(
        "INSERT INTO {DB}.events (site_id, timestamp, event_id, session_id, visitor_id, kind, \
         hostname, pathname, channel, source) VALUES {}",
        rows.join(", ")
    ))
    .await
    .unwrap();
}

async fn visits(ch: &Ch) -> Vec<Visit> {
    ch.client()
        .query(
            "SELECT session_id,
                    tupleElement(min(visit), 'channel') AS channel,
                    tupleElement(min(visit), 'source') AS source,
                    sum(pageviews) AS pageviews,
                    max(counts) AS counts
             FROM sessions_mv GROUP BY session_id ORDER BY session_id",
        )
        .fetch_all::<Visit>()
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "needs a ClickHouse server"]
async fn an_old_rollup_is_rebuilt_with_the_first_event_visit() {
    let admin = connect("default");
    admin
        .exec(&format!("DROP DATABASE IF EXISTS {DB}"))
        .await
        .unwrap();
    admin.exec(&format!("CREATE DATABASE {DB}")).await.unwrap();
    let ch = connect(DB);
    let events = micaforge_store::ch::TABLES
        .iter()
        .find(|t| t.name == "events")
        .unwrap();
    ch.exec(&events.create_sql(DB)).await.unwrap();
    ch.exec(OLD_TABLE).await.unwrap();
    ch.exec(OLD_VIEW).await.unwrap();

    // Session "a": arrives from search, then moves on the site (internal, and
    // the site itself as the source on rows stored before ingest cleared it),
    // in separate inserts so the old rollup keeps several partial rows.
    // Session "b": a page report alone, from a tab left open.
    insert(
        &ch,
        &[hit(
            "2026-11-30 23:59:00",
            "a",
            "pageview",
            "internal",
            "example.com",
        )],
    )
    .await;
    insert(
        &ch,
        &[hit(
            "2026-11-30 23:58:00",
            "a",
            "pageview",
            "search",
            "google",
        )],
    )
    .await;
    insert(
        &ch,
        &[hit(
            "2026-12-01 00:01:00",
            "a",
            "pageview",
            "internal",
            "example.com",
        )],
    )
    .await;
    insert(
        &ch,
        &[hit(
            "2026-12-01 00:02:00",
            "b",
            "engagement",
            "internal",
            "example.com",
        )],
    )
    .await;

    ch.init_schema().await.unwrap();
    // Live inserts after the swap reach the new rollup.
    insert(
        &ch,
        &[hit(
            "2026-12-01 00:03:00",
            "a",
            "pageview",
            "internal",
            "example.com",
        )],
    )
    .await;
    // A second boot changes nothing.
    ch.init_schema().await.unwrap();

    let got = visits(&ch).await;
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0].session_id, "a");
    assert_eq!(
        (got[0].channel.as_str(), got[0].source.as_str()),
        ("search", "google")
    );
    assert_eq!(got[0].pageviews, 4);
    assert_eq!(got[0].counts, 1);
    assert_eq!(got[1].session_id, "b");
    assert_eq!(got[1].source, "", "an internal hit names no source");
    assert_eq!(got[1].counts, 0);

    let leftovers: u64 = ch
        .client()
        .query("SELECT count() FROM system.tables WHERE database = ? AND name LIKE 'sessions_mv_next%'")
        .bind(DB)
        .fetch_one()
        .await
        .unwrap();
    assert_eq!(leftovers, 0);

    admin.exec(&format!("DROP DATABASE {DB}")).await.unwrap();
}
