//! `ai_session_questions` — questions asked of many sessions at once.
//!
//! A row is written when the question is asked, updated as the sessions are
//! read, and closed once, as done with its result or as failed with its
//! reason. Every read takes the owner as well as the id, as
//! [`super::ai`] does, so a leaked id reads as not found.
//!
//! ## A question nobody is answering
//!
//! The work runs on a task inside the server process. A restart ends the task
//! and leaves its row `running` forever, unless something says otherwise.
//! [`STALE_AFTER_SECS`] is that something: a running question is touched after
//! every batch of sessions, so one untouched for longer than a whole question
//! may take is one whose task is gone, and every read closes it as failed
//! before answering.

use chrono::{DateTime, Utc};
use micaforge_core::Result;
use serde_json::Value as Json;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::models::or_missing;
use crate::pg::PgPool;

/// Seconds without progress after which a running question is closed.
///
/// Longer than the server's whole deadline for one question, so a slow
/// question that is still working is never closed under it.
pub const STALE_AFTER_SECS: i64 = 6 * 60;

/// The reason a closed stale question gives.
const STALE_ERROR: &str = "the server stopped before this question was answered; ask it again";

/// One question.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SessionQuestion {
    /// UUIDv7 primary key.
    pub id: Uuid,
    /// Site, by UUID.
    pub site_id: Uuid,
    /// The person who asked.
    pub user_id: Uuid,
    /// The question.
    pub question: String,
    /// The window, timezone, filters and `recorded` flag it was asked over.
    pub scope: Json,
    /// `running`, `done` or `failed`.
    pub status: String,
    /// Sessions in scope, before the cap.
    pub matched: i64,
    /// Sessions it reads.
    pub total: i32,
    /// Sessions read so far.
    pub read: i32,
    /// The answer, once done.
    pub result: Option<Json>,
    /// Why it failed, once failed.
    pub error: Option<String>,
    /// When it was asked.
    pub created_at: DateTime<Utc>,
    /// When it last moved.
    pub updated_at: DateTime<Utc>,
}

/// One question in a list, without its answer.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SessionQuestionSummary {
    /// UUIDv7 primary key.
    pub id: Uuid,
    /// The question.
    pub question: String,
    /// `running`, `done` or `failed`.
    pub status: String,
    /// Sessions in scope, before the cap.
    pub matched: i64,
    /// Sessions read so far.
    pub read: i32,
    /// Whether only recorded sessions were read.
    pub recorded: bool,
    /// When it was asked.
    pub created_at: DateTime<Utc>,
}

const COLS: &str = "id, site_id, user_id, question, scope, status, matched, total, read, result, \
                    error, created_at, updated_at";

/// Record a question as asked and running.
pub async fn create(
    pool: &PgPool,
    id: Uuid,
    site_id: Uuid,
    user_id: Uuid,
    question: &str,
    scope: &Json,
) -> Result<SessionQuestion> {
    let row = sqlx::query_as::<_, SessionQuestion>(AssertSqlSafe(format!(
        "INSERT INTO ai_session_questions (id, site_id, user_id, question, scope)
         VALUES ($1, $2, $3, $4, $5) RETURNING {COLS}"
    )))
    .bind(id)
    .bind(site_id)
    .bind(user_id)
    .bind(question)
    .bind(scope)
    .fetch_one(pool)
    .await?;
    Ok(row)
}

/// Move a running question's progress.
pub async fn progress(pool: &PgPool, id: Uuid, matched: i64, total: i32, read: i32) -> Result<()> {
    sqlx::query(
        "UPDATE ai_session_questions
         SET matched = $2, total = $3, read = $4, updated_at = now()
         WHERE id = $1 AND status = 'running'",
    )
    .bind(id)
    .bind(matched)
    .bind(total)
    .bind(read)
    .execute(pool)
    .await?;
    Ok(())
}

/// Close a running question with its answer.
pub async fn finish(pool: &PgPool, id: Uuid, read: i32, result: &Json) -> Result<()> {
    sqlx::query(
        "UPDATE ai_session_questions
         SET status = 'done', read = $2, result = $3, updated_at = now()
         WHERE id = $1 AND status = 'running'",
    )
    .bind(id)
    .bind(read)
    .bind(result)
    .execute(pool)
    .await?;
    Ok(())
}

/// Close a running question as failed.
pub async fn fail(pool: &PgPool, id: Uuid, error: &str) -> Result<()> {
    sqlx::query(
        "UPDATE ai_session_questions
         SET status = 'failed', error = $2, updated_at = now()
         WHERE id = $1 AND status = 'running'",
    )
    .bind(id)
    .bind(error)
    .execute(pool)
    .await?;
    Ok(())
}

/// Close `user_id`'s running questions whose task is gone. See the module.
async fn close_stale(pool: &PgPool, user_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE ai_session_questions
         SET status = 'failed', error = $2, updated_at = now()
         WHERE user_id = $1 AND status = 'running'
           AND updated_at < now() - make_interval(secs => $3)",
    )
    .bind(user_id)
    .bind(STALE_ERROR)
    .bind(STALE_AFTER_SECS as f64)
    .execute(pool)
    .await?;
    Ok(())
}

/// One question, only if `user_id` asked it.
pub async fn get(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<SessionQuestion> {
    close_stale(pool, user_id).await?;
    let row = sqlx::query_as::<_, SessionQuestion>(AssertSqlSafe(format!(
        "SELECT {COLS} FROM ai_session_questions WHERE id = $1 AND user_id = $2"
    )))
    .bind(id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    or_missing(row, "question")
}

/// A person's questions on one site, newest first.
pub async fn list(
    pool: &PgPool,
    user_id: Uuid,
    site_id: Uuid,
    limit: i64,
) -> Result<Vec<SessionQuestionSummary>> {
    close_stale(pool, user_id).await?;
    let rows = sqlx::query_as::<_, SessionQuestionSummary>(
        "SELECT id, question, status, matched, read,
                coalesce((scope ->> 'recorded')::boolean, false) AS recorded, created_at
         FROM ai_session_questions
         WHERE user_id = $1 AND site_id = $2
         ORDER BY created_at DESC
         LIMIT $3",
    )
    .bind(user_id)
    .bind(site_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Delete a question, only if `user_id` asked it. Returns whether a row went.
pub async fn delete(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<bool> {
    let done = sqlx::query("DELETE FROM ai_session_questions WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}
