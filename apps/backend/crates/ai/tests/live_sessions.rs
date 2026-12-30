//! A question about sessions, end to end: real rows in a live ClickHouse, a
//! fake model on a loopback port, and the counted answer.
//!
//! What it proves that the unit tests cannot: the session reads and the
//! replay reads are statements ClickHouse accepts, a filter chooses the
//! sessions while their transcripts carry every hit, a recording's click
//! reaches the model by its label, and every count in the answer is the
//! server's.
//!
//! Opt in with
//! `MICAFORGE_TEST_CLICKHOUSE_URL=http://user:password@127.0.0.1:8123`
//! and `cargo test -p micaforge-ai --test live_sessions -- --ignored`.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use chrono::{Duration, Utc};
use micaforge_ai::{ask_sessions, BaseQuery, Llm, SessionsProgress, ToolCtx};
use micaforge_core::config::{ChatApps, FeedbackChannel, LlmConfig};
use micaforge_core::{filters, Config};
use micaforge_store::ch::{EventRow, ReplayRow};
use micaforge_store::models::sites::Site;
use micaforge_store::{Ch, PgPool};
use serde_json::{json, Value};
use uuid::Uuid;

const SITE: u16 = 9;

fn event(minutes_ago: i64, kind: &str, name: &str, path: &str, session: &str) -> EventRow {
    EventRow {
        site_id: SITE,
        timestamp: Utc::now() - Duration::minutes(minutes_ago),
        event_id: micaforge_core::new_id(),
        session_id: session.into(),
        visitor_id: format!("v-{session}"),
        kind: kind.into(),
        event_name: name.into(),
        hostname: "acme.test".into(),
        pathname: path.into(),
        browser: "Safari".into(),
        os: "macOS".into(),
        device_type: "desktop".into(),
        ..EventRow::default()
    }
}

fn frame(minutes_ago: i64, seq: u32, kind: u8, data: Value) -> ReplayRow {
    ReplayRow {
        site_id: SITE,
        session_id: "s-compare".into(),
        timestamp: Utc::now() - Duration::minutes(minutes_ago),
        seq,
        event_type: kind,
        data: data.to_string(),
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

/// The fake model: it answers a reading call from the transcripts it is
/// shown, and a grouping call with one theme that also names a session
/// nobody asked about.
async fn completions(
    State(seen): State<Arc<Mutex<Vec<Value>>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    seen.lock().unwrap().push(body.clone());
    let system = body["messages"][0]["content"].as_str().unwrap_or("");
    let user = body["messages"][1]["content"].as_str().unwrap_or("");
    let content = if system.contains("You group the answers") {
        // Each line is `S2: answer [Label]`. Every reference is named twice
        // and one is invented, to prove the server counts.
        let with = |label: &str| -> Vec<String> {
            user.lines()
                .filter(|l| l.ends_with(&format!("[{label}]")))
                .filter_map(|l| l.split(':').next())
                .flat_map(|r| [r.to_string(), r.to_string()])
                .chain(["S42".to_string()])
                .collect()
        };
        json!({
            "summary": "Visitors compared plans or hit an error before leaving.",
            "themes": [
                { "label": "Comparing", "description": "Compared the plans.", "sessions": with("Comparing") },
                { "label": "Bug", "description": "Saw an error.", "sessions": with("Bug") }
            ]
        })
    } else {
        let sessions: Vec<Value> = user
            .split("<session ")
            .skip(1)
            .map(|block| {
                let reference = block.split('>').next().unwrap_or("");
                if block.contains("Compare plans") {
                    json!({ "ref": reference, "relevant": true, "answer": "Compared the plans, then left.", "labels": ["Comparing"] })
                } else if block.contains("error on /pricing") {
                    json!({ "ref": reference, "relevant": true, "answer": "Hit an error on the pricing page.", "labels": ["Bug"] })
                } else {
                    json!({ "ref": reference, "relevant": false, "answer": "", "labels": [] })
                }
            })
            .collect();
        json!({ "sessions": sessions })
    };
    Json(json!({
        "choices": [{ "message": { "role": "assistant", "content": format!("```json\n{content}\n```") } }]
    }))
}

fn config() -> Config {
    Config {
        bind_addr: "127.0.0.1:0".into(),
        database_url: "postgres://localhost/micaforge".into(),
        clickhouse_url: "http://127.0.0.1:9".into(),
        clickhouse_db: "micaforge".into(),
        clickhouse_user: "default".into(),
        clickhouse_password: String::new(),
        redis_url: "redis://127.0.0.1:6379".into(),
        public_url: "http://localhost:8080".into(),
        dashboard_url: "http://localhost:4321".into(),
        secret_key_base: "x".repeat(48),
        geoip_city_path: None,
        geoip_asn_path: None,
        retention_days: 0,
        replay_retention_days: 30,
        disable_registration: false,
        max_sites_per_org: 0,
        max_orgs_per_user: 0,
        self_hosted: true,
        smtp_url: None,
        cloudflare_email_token: None,
        cloudflare_account_id: None,
        mail_from: "Micaforge <noreply@localhost>".into(),
        log_format: "text".into(),
        worker_concurrency: 2,
        llm: None,
        chat: ChatApps::default(),
        feedback_channel: FeedbackChannel::default(),
        region: "default".into(),
        links_host: None,
        google_oauth: None,
        github_oauth: None,
        billing_enabled: false,
        billing_plans: Vec::new(),
        stripe: None,
        turmite: None,
        search_console: None,
        github_app: None,
        mcp_self_site: None,
    }
}

#[tokio::test]
#[ignore = "needs a ClickHouse server"]
async fn a_question_reads_each_session_and_counts_the_answers() {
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

    let mut error = event(28, "error", "", "/pricing", "s-error");
    error.props = r#"{"name":"TypeError","message":"plan is undefined","filename":"https://acme.test/app.js"}"#.into();
    insert(
        &ch,
        "events",
        &[
            // Compared plans on /pricing, then read the docs: the filter
            // matches the first hit, and the transcript must still carry the
            // second.
            event(40, "pageview", "", "/pricing", "s-compare"),
            event(38, "pageview", "", "/docs", "s-compare"),
            // Hit an error on /pricing.
            event(30, "pageview", "", "/pricing", "s-error"),
            error,
            // Never saw /pricing: the filter leaves it out.
            event(20, "pageview", "", "/blog", "s-blog"),
        ],
    )
    .await;
    let button = json!({
        "type": 2, "id": 3, "tagName": "button", "attributes": {},
        "childNodes": [{ "type": 3, "id": 4, "textContent": "Compare plans" }]
    });
    insert(
        &ch,
        "replay_events",
        &[
            frame(
                40,
                0,
                4,
                json!({ "href": "https://acme.test/pricing", "width": 1280, "height": 800 }),
            ),
            frame(
                40,
                1,
                2,
                json!({ "node": { "type": 0, "id": 1, "childNodes": [
                { "type": 2, "id": 2, "tagName": "body", "attributes": {}, "childNodes": [button] }
            ] }, "initialOffset": { "top": 0, "left": 0 } }),
            ),
            frame(
                39,
                2,
                3,
                json!({ "source": 1, "positions": [{ "x": 1, "y": 1, "id": 3, "timeOffset": 0 }] }),
            ),
            frame(
                39,
                3,
                3,
                json!({ "source": 2, "type": 2, "id": 4, "x": 10, "y": 10 }),
            ),
        ],
    )
    .await;

    let seen = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/v1/chat/completions", post(completions))
        .with_state(Arc::clone(&seen));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let llm = Llm::new(&LlmConfig {
        base_url: format!("http://{addr}/v1"),
        model: "test-model".into(),
        api_key: None,
        timeout_secs: 5,
        daily_limit: 0,
    });

    let pricing =
        filters::parse_filters(r#"[{"dimension":"pathname","op":"is","value":"/pricing"}]"#)
            .expect("a filter");
    let ctx = ToolCtx {
        ch: ch.clone(),
        pg: PgPool::connect_lazy("postgres://nobody@127.0.0.1:9/none").unwrap(),
        http: reqwest::Client::new(),
        cfg: Arc::new(config()),
        site: Site {
            id: Uuid::from_u128(1),
            site_id: i32::from(SITE),
            org_id: Uuid::from_u128(2),
            domain: "acme.test".into(),
            name: "Acme".into(),
            timezone: "UTC".into(),
            public: false,
            salt_rotated_at: None,
            created_at: Utc::now(),
            settings: json!({}),
        },
        base: BaseQuery {
            range: Some("24h".into()),
            filters: Some(pricing),
            ..BaseQuery::default()
        },
    };

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let answer = ask_sessions(
        &llm,
        &ctx,
        "Why did visitors leave /pricing?",
        false,
        Some(&tx),
        std::time::Duration::from_secs(30),
    )
    .await
    .expect("an answer");
    drop(tx);
    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }

    // Recorded sessions only: one.
    let only_recorded = ask_sessions(
        &llm,
        &ctx,
        "Why?",
        true,
        None,
        std::time::Duration::from_secs(30),
    )
    .await
    .expect("an answer");
    ch.client()
        .query(&format!("DROP DATABASE IF EXISTS {db}"))
        .execute()
        .await
        .ok();

    assert_eq!(
        events.first(),
        Some(&SessionsProgress::Chosen {
            matched: 2,
            total: 2
        })
    );
    assert_eq!(events.last(), Some(&SessionsProgress::Read { read: 2 }));

    let sent = seen.lock().unwrap().clone();
    let reading = sent[0]["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        reading.contains("clicked button \"Compare plans\""),
        "{reading}"
    );
    assert!(
        reading.contains("viewed /docs"),
        "unfiltered hits: {reading}"
    );
    assert!(
        !reading.contains("/blog"),
        "the filter chose the sessions: {reading}"
    );
    assert!(!reading.contains("v-s-"), "no visitor hash: {reading}");

    assert_eq!(answer.read, 2);
    assert_eq!(answer.relevant, 2);
    let themes: Vec<(&str, usize)> = answer
        .themes
        .iter()
        .map(|t| (t.label.as_str(), t.count))
        .collect();
    // Each session named twice and S42 invented: the server counts one each.
    assert_eq!(themes, vec![("Comparing", 1), ("Bug", 1)]);
    let compare = answer
        .sessions
        .iter()
        .find(|s| s.session_id == "s-compare")
        .expect("the compared session");
    assert!(compare.recorded);
    assert_eq!(compare.pages, 2);
    assert_eq!(compare.exit_path, "/docs");
    assert_eq!(compare.themes, vec![0]);
    let errored = answer
        .sessions
        .iter()
        .find(|s| s.session_id == "s-error")
        .unwrap();
    assert!(!errored.recorded);
    assert_eq!(errored.answer, "Hit an error on the pricing page.");

    assert_eq!(only_recorded.read, 1);
    assert_eq!(only_recorded.sessions[0].session_id, "s-compare");
}
