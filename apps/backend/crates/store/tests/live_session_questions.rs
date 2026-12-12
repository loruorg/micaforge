//! The session-question model, against a live Postgres.
//!
//! What only a live database can show: the two CHECKs that tie `result` to
//! `done` and `error` to `failed`, the closing of an abandoned question, and
//! that a question is the asker's alone.
//!
//! Opt in with
//! `MICAFORGE_TEST_DATABASE_URL=postgres://user:pass@127.0.0.1:5432/postgres`
//! and `cargo test -p micaforge-store --test live_session_questions -- --ignored`.

use micaforge_core::new_id;
use micaforge_store::models::session_questions as questions;
use micaforge_store::pg;
use serde_json::json;
use sqlx::AssertSqlSafe;

#[tokio::test]
#[ignore = "needs a Postgres server"]
async fn a_question_runs_closes_once_and_belongs_to_its_asker() {
    let admin_url = std::env::var("MICAFORGE_TEST_DATABASE_URL")
        .expect("set MICAFORGE_TEST_DATABASE_URL to run this test");
    let database = format!("mf_live_questions_{}", std::process::id());
    let admin = pg::connect(&admin_url).await.unwrap();
    sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {database}")))
        .execute(&admin)
        .await
        .unwrap();
    let (server, _) = admin_url.rsplit_once('/').unwrap();
    let pool = pg::connect(&format!("{server}/{database}")).await.unwrap();
    pg::migrate(&pool).await.expect("every migration applies");

    let (user, other, org, site) = (new_id(), new_id(), new_id(), new_id());
    for (id, email) in [(user, "a@example.com"), (other, "b@example.com")] {
        sqlx::query("INSERT INTO users (id, email, name) VALUES ($1, $2, 'A')")
            .bind(id)
            .bind(email)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO organizations (id, name, slug, owner_id) VALUES ($1, 'Org', 'org', $2)",
    )
    .bind(org)
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sites (id, org_id, domain, name) VALUES ($1, $2, 'example.com', 'Ex')",
    )
    .bind(site)
    .bind(org)
    .execute(&pool)
    .await
    .unwrap();

    let scope = json!({ "range": "7d", "recorded": true });
    let asked = questions::create(&pool, new_id(), site, user, "Why?", &scope)
        .await
        .unwrap();
    assert_eq!(asked.status, "running");
    questions::progress(&pool, asked.id, 2_310, 100, 40)
        .await
        .unwrap();
    let running = questions::get(&pool, asked.id, user).await.unwrap();
    assert_eq!(
        (running.matched, running.total, running.read),
        (2_310, 100, 40)
    );

    let result = json!({ "summary": "s", "themes": [] });
    questions::finish(&pool, asked.id, 97, &result)
        .await
        .unwrap();
    // Closed once: a late failure does not overwrite the answer.
    questions::fail(&pool, asked.id, "late").await.unwrap();
    let done = questions::get(&pool, asked.id, user).await.unwrap();
    assert_eq!(done.status, "done");
    assert_eq!(done.read, 97);
    assert_eq!(done.result, Some(result));
    assert_eq!(done.error, None);

    // The CHECKs refuse a done row without a result.
    assert!(
        sqlx::query("UPDATE ai_session_questions SET result = NULL WHERE id = $1")
            .bind(asked.id)
            .execute(&pool)
            .await
            .is_err()
    );

    // Another person reads nothing and deletes nothing.
    assert!(questions::get(&pool, asked.id, other).await.is_err());
    assert!(!questions::delete(&pool, asked.id, other).await.unwrap());

    // A running question nobody touched for longer than a question may take
    // is closed as failed on the next read.
    let abandoned = questions::create(&pool, new_id(), site, user, "Stuck?", &json!({}))
        .await
        .unwrap();
    sqlx::query(
        "UPDATE ai_session_questions SET updated_at = now() - interval '1 hour' WHERE id = $1",
    )
    .bind(abandoned.id)
    .execute(&pool)
    .await
    .unwrap();
    let listed = questions::list(&pool, user, site, 10).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, abandoned.id, "newest first");
    assert_eq!(listed[0].status, "failed");
    assert!(listed[1].recorded);
    let closed = questions::get(&pool, abandoned.id, user).await.unwrap();
    assert!(closed.error.unwrap().contains("ask it again"));

    assert!(questions::delete(&pool, asked.id, user).await.unwrap());
    assert_eq!(
        questions::list(&pool, user, site, 10).await.unwrap().len(),
        1
    );

    pool.close().await;
    sqlx::query(AssertSqlSafe(format!("DROP DATABASE {database}")))
        .execute(&admin)
        .await
        .unwrap();
}
