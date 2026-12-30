//! `help_mail`: the one help email of the hosted service, and who refused it.

use chrono::{DateTime, Duration, Utc};
use micaforge_core::Result;
use uuid::Uuid;

use crate::pg::PgPool;

/// A new account gets the help email this long after it was made, not sooner.
pub const AFTER: Duration = Duration::days(3);

/// An older account does not get it: whoever left it this long has moved on.
pub const UNTIL: Duration = Duration::days(14);

/// An account that may need help, and one of its sites when it has any.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Candidate {
    /// The person.
    pub user_id: Uuid,
    /// Their address.
    pub email: String,
    /// The numeric ids of the sites in the organisations they own.
    pub site_ids: Vec<i32>,
    /// The newest of those sites.
    pub newest_site: Option<i32>,
    /// Its domain.
    pub domain: Option<String>,
}

/// Accounts from [`UNTIL`] to [`AFTER`] ago that own an organisation, had no
/// help email and did not refuse it.
pub async fn candidates(pool: &PgPool, now: DateTime<Utc>) -> Result<Vec<Candidate>> {
    let rows = sqlx::query_as::<_, Candidate>(
        "SELECT u.id AS user_id, u.email::text AS email,
                COALESCE(array_agg(s.site_id) FILTER (WHERE s.id IS NOT NULL), '{}') AS site_ids,
                (array_agg(s.site_id ORDER BY s.created_at DESC) FILTER (WHERE s.id IS NOT NULL))[1] AS newest_site,
                (array_agg(s.domain ORDER BY s.created_at DESC) FILTER (WHERE s.id IS NOT NULL))[1] AS domain
         FROM users u
         JOIN organizations o ON o.owner_id = u.id
         LEFT JOIN sites s ON s.org_id = o.id
         LEFT JOIN help_mail h ON h.user_id = u.id
         WHERE u.created_at > $1 AND u.created_at <= $2
           AND u.email_verified_at IS NOT NULL
           AND h.setup_sent_at IS NULL AND h.unsubscribed_at IS NULL
         GROUP BY u.id",
    )
    .bind(now - UNTIL)
    .bind(now - AFTER)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Claim the right to send the email. `true` for exactly one caller.
pub async fn claim_setup(pool: &PgPool, user_id: Uuid) -> Result<bool> {
    let done = sqlx::query(
        "INSERT INTO help_mail (user_id, setup_sent_at) VALUES ($1, now())
         ON CONFLICT (user_id) DO UPDATE SET setup_sent_at = now()
         WHERE help_mail.setup_sent_at IS NULL AND help_mail.unsubscribed_at IS NULL",
    )
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Give back a claim whose email could not be sent.
pub async fn release_setup(pool: &PgPool, user_id: Uuid) -> Result<()> {
    sqlx::query("UPDATE help_mail SET setup_sent_at = NULL WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Whether a person takes help email.
pub async fn wanted(pool: &PgPool, user_id: Uuid) -> Result<bool> {
    let refused: Option<bool> =
        sqlx::query_scalar("SELECT unsubscribed_at IS NOT NULL FROM help_mail WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(!refused.unwrap_or(false))
}

/// Remember whether a person takes help email. An account that is gone is not
/// an error: its unsubscribe link still works and has nothing left to do.
pub async fn set_wanted(pool: &PgPool, user_id: Uuid, wanted: bool) -> Result<()> {
    sqlx::query(
        "INSERT INTO help_mail (user_id, unsubscribed_at)
         SELECT id, CASE WHEN $2 THEN NULL ELSE now() END FROM users WHERE id = $1
         ON CONFLICT (user_id) DO UPDATE SET unsubscribed_at = EXCLUDED.unsubscribed_at",
    )
    .bind(user_id)
    .bind(wanted)
    .execute(pool)
    .await?;
    Ok(())
}
