//! `users` — the person behind a sign-in. `docs/CONTRACT.md` §2.
//!
//! This is the only table in the product that holds a personal identifier. It is
//! not part of the analytics data path: no event row references a user, and
//! nothing here is joined against ClickHouse. That separation is what lets the
//! privacy claim be an engineering fact rather than a policy.
//!
//! There is no credential column. A person signs in with a one-time code sent
//! to `email` (`routes::auth` in the server), so the address is the account and
//! proving control of the mailbox is the sign-in. The only secret kept here is
//! the sealed TOTP seed of an account that turned two-factor on.

use chrono::{DateTime, Utc};
use micaforge_core::Result;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::models::{clamp_limit, or_missing};
use crate::pg::PgPool;

/// A registered user.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct User {
    /// UUIDv7 primary key.
    pub id: Uuid,
    /// The address sign-in codes are sent to, unique case-insensitively.
    pub email: String,
    /// Display name.
    pub name: String,
    /// Avatar URL, when the user set one.
    pub avatar_url: Option<String>,
    /// When the address was confirmed. Every sign-in confirms it, since a code
    /// only arrives at a mailbox its reader controls; `None` is left only on an
    /// account that has not signed in since it was created by a password build.
    pub email_verified_at: Option<DateTime<Utc>>,
    /// TOTP seed sealed with XChaCha20-Poly1305.
    ///
    /// Sealed rather than hashed because it has to be recovered to verify a
    /// code. Open it with `micaforge_core::crypto::open` and a key derived for
    /// the `totp` purpose.
    pub totp_secret_sealed: Option<Vec<u8>>,
    /// Row creation time.
    pub created_at: DateTime<Utc>,
}

impl User {
    /// True when two-factor authentication is set up.
    pub fn has_totp(&self) -> bool {
        self.totp_secret_sealed.is_some()
    }
}

/// Every column, in declaration order.
///
/// `email` is cast to `text` deliberately. The column is `citext` so that two
/// registrations differing only in case collide, and `citext` is an extension
/// type the driver has no decoder for. The cast makes the read work whether the
/// deployment has the extension or a `lower(email)` unique index instead.
const COLS: &str = "id, email::text AS email, name, avatar_url, \
     email_verified_at, totp_secret_sealed, created_at";

/// Insert a user.
///
/// `id` is supplied rather than generated here so the caller can reference the
/// new user (in an org membership, in an audit line) inside the same
/// transaction, before this row is committed.
///
/// A second account for an address that already has one is a
/// [`micaforge_core::Error::Conflict`], from the unique index on `email`.
pub async fn create(pool: &PgPool, id: Uuid, email: &str, name: &str) -> Result<User> {
    let row = sqlx::query_as::<_, User>(AssertSqlSafe(format!(
        "INSERT INTO users (id, email, name, created_at)
         VALUES ($1, $2, $3, now())
         RETURNING {COLS}"
    )))
    .bind(id)
    .bind(email.trim().to_lowercase())
    .bind(name.trim())
    .fetch_one(pool)
    .await?;
    Ok(row)
}

/// Fetch by primary key.
pub async fn get(pool: &PgPool, id: Uuid) -> Result<User> {
    let row = sqlx::query_as::<_, User>(AssertSqlSafe(format!(
        "SELECT {COLS} FROM users WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    or_missing(row, "user")
}

/// Fetch by email address.
///
/// Returns `Option` rather than a `404`, because the caller is a sign-in and it
/// must answer identically whether the address has an account or not. Turning
/// "no such user" into a distinguishable response would make the sign-in
/// endpoints an account enumeration oracle.
pub async fn find_by_email(pool: &PgPool, email: &str) -> Result<Option<User>> {
    let row = sqlx::query_as::<_, User>(AssertSqlSafe(format!(
        "SELECT {COLS} FROM users WHERE email = $1"
    )))
    .bind(email.trim().to_lowercase())
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// List users, newest first. Admin surface only.
pub async fn list(pool: &PgPool, limit: Option<i64>, offset: i64) -> Result<Vec<User>> {
    let rows = sqlx::query_as::<_, User>(AssertSqlSafe(format!(
        "SELECT {COLS} FROM users ORDER BY created_at DESC, id DESC LIMIT $1 OFFSET $2"
    )))
    .bind(clamp_limit(limit))
    .bind(offset.max(0))
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// How many users exist.
///
/// The install decides whether the first registration becomes the owner from
/// this, so it is a real query and not a cached number.
pub async fn count(pool: &PgPool) -> Result<i64> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await?;
    Ok(n)
}

/// Update the fields a user can edit about themselves.
pub async fn update_profile(
    pool: &PgPool,
    id: Uuid,
    name: &str,
    avatar_url: Option<&str>,
) -> Result<User> {
    let row = sqlx::query_as::<_, User>(AssertSqlSafe(format!(
        "UPDATE users SET name = $2, avatar_url = $3 WHERE id = $1 RETURNING {COLS}"
    )))
    .bind(id)
    .bind(name.trim())
    .bind(avatar_url)
    .fetch_optional(pool)
    .await?;
    or_missing(row, "user")
}

/// Mark the address confirmed, if it is not already.
///
/// The `IS NULL` guard keeps the original confirmation time rather than moving
/// it forward on every sign-in.
pub async fn mark_email_verified(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE users SET email_verified_at = now() WHERE id = $1 AND email_verified_at IS NULL",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Store or clear the sealed TOTP seed. `None` disables two-factor.
pub async fn set_totp(pool: &PgPool, id: Uuid, sealed: Option<&[u8]>) -> Result<()> {
    sqlx::query("UPDATE users SET totp_secret_sealed = $2 WHERE id = $1")
        .bind(id)
        .bind(sealed)
        .execute(pool)
        .await?;
    Ok(())
}

/// Delete a user.
///
/// Their events are unaffected, because no event ever referenced them.
pub async fn delete(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Instance admins
// ---------------------------------------------------------------------------

/// Addresses named by `MICAFORGE_ADMIN_EMAILS`, lower-cased, read once.
///
/// Read once rather than per request for the same reason `Config` is: the
/// environment does not change under a running process, and an authorisation
/// check that re-read it would invite the belief that it could be changed
/// without a restart.
static ADMIN_EMAILS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
    std::env::var("MICAFORGE_ADMIN_EMAILS")
        .unwrap_or_default()
        .split(',')
        .map(|entry| entry.trim().to_lowercase())
        .filter(|entry| !entry.is_empty())
        .collect()
});

/// Is this account an instance admin?
///
/// Either the address is listed in `MICAFORGE_ADMIN_EMAILS` and verified, or
/// the account is the first one registered. The server's `routes::admin`
/// explains why. Instance admins and the organisations they own are never
/// limited by a plan.
pub async fn is_instance_admin(pool: &PgPool, user: &User) -> Result<bool> {
    if listed_and_verified(&ADMIN_EMAILS, user) {
        return Ok(true);
    }

    // Oldest account by creation, ties broken by id so the answer is stable
    // even for two rows written in the same millisecond.
    let first: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM users ORDER BY created_at ASC, id ASC LIMIT 1")
            .fetch_optional(pool)
            .await?;

    Ok(first == Some(user.id))
}

/// The addresses of every instance admin, for a notice meant for them.
///
/// The same two rules as [`is_instance_admin`]: every listed address whose
/// account has verified it, and the first account. Deduplicated, because the
/// first account is often also listed.
pub async fn instance_admin_addresses(pool: &PgPool) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for address in ADMIN_EMAILS.iter() {
        if let Some(user) = find_by_email(pool, address).await? {
            if listed_and_verified(&ADMIN_EMAILS, &user) {
                out.push(user.email.to_lowercase());
            }
        }
    }
    let first: Option<String> =
        sqlx::query_scalar("SELECT email::text FROM users ORDER BY created_at ASC, id ASC LIMIT 1")
            .fetch_optional(pool)
            .await?;
    if let Some(email) = first {
        let email = email.to_lowercase();
        if !out.contains(&email) {
            out.push(email);
        }
    }
    Ok(out)
}

/// The `MICAFORGE_ADMIN_EMAILS` rule: listed, and the address proven.
///
/// A code sign-in proves the address, but an account carried over from a
/// password build may never have done so, and a listed but unverified account
/// proves only that somebody typed the address into a form.
fn listed_and_verified(listed: &[String], user: &User) -> bool {
    let email = user.email.trim().to_lowercase();
    user.email_verified_at.is_some() && listed.contains(&email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_address_counts_only_once_it_is_verified() {
        let listed = vec!["ops@example.com".to_string()];
        let mut user = User {
            id: Uuid::nil(),
            email: "  Ops@Example.com ".into(),
            name: "Ops".into(),
            avatar_url: None,
            email_verified_at: None,
            totp_secret_sealed: None,
            created_at: Utc::now(),
        };
        // Holds the listed address, never proved it.
        assert!(!listed_and_verified(&listed, &user));

        user.email_verified_at = Some(Utc::now());
        assert!(listed_and_verified(&listed, &user));

        user.email = "someone@example.com".into();
        assert!(!listed_and_verified(&listed, &user));
    }
}
