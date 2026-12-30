//! `prepaid_orders`: plans paid for in advance, one month or one year at a time.
//!
//! See `migrations/0060_prepaid_orders.sql` for why this is not a row of
//! `org_billing`.

use chrono::{DateTime, Duration, Months, Utc};
use micaforge_core::config::Interval;
use micaforge_core::{new_id, Error, Result};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::models::billing::PAID_STATUSES;
use crate::pg::PgPool;

/// How long before the end of the paid time the owner gets an email, and a card
/// subscription can take over.
pub const ENDING: Duration = Duration::days(7);

/// A stretch of time that is paid for.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Period {
    /// The configured plan.
    pub plan_id: String,
    /// `month` or `year`.
    pub billing_interval: String,
    /// When it starts.
    pub period_start: DateTime<Utc>,
    /// When it ends.
    pub period_end: DateTime<Utc>,
}

/// What to sell.
#[derive(Debug, Clone, Copy)]
pub struct NewOrder<'a> {
    /// Who buys.
    pub org_id: Uuid,
    /// The configured plan.
    pub plan_id: &'a str,
    /// For how long.
    pub interval: Interval,
    /// The price in minor units (cents).
    pub amount: i64,
    /// ISO 4217, lower case.
    pub currency: &'a str,
}

/// What a final payment did to its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settlement {
    /// The order is paid now, and this is the time it bought.
    Paid {
        /// The organisation.
        org_id: Uuid,
        /// The time it bought.
        period: Period,
    },
    /// The order was paid or refunded before. Nothing changed.
    Repeated,
    /// The payment is for another price than the order.
    WrongPrice,
    /// There is no such order: its organisation is gone.
    Unknown,
}

/// The paid time of an organisation that is about to end.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Ending {
    /// The order whose period ends last.
    pub id: Uuid,
    /// The organisation.
    pub org_id: Uuid,
    /// The configured plan.
    pub plan_id: String,
    /// When the paid time ends.
    pub period_end: DateTime<Utc>,
}

const PERIOD_COLS: &str = "plan_id, billing_interval, period_start, period_end";

/// Write an order that waits for its payment. Its id goes to the gateway.
pub async fn create(pool: &PgPool, order: NewOrder<'_>) -> Result<Uuid> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO prepaid_orders (id, org_id, plan_id, billing_interval, amount, currency)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(order.org_id)
    .bind(order.plan_id)
    .bind(order.interval.as_str())
    .bind(order.amount)
    .bind(order.currency)
    .execute(pool)
    .await?;
    Ok(id)
}

/// Remember the gateway's invoice of an order.
pub async fn set_invoice(pool: &PgPool, id: Uuid, invoice_id: &str) -> Result<()> {
    sqlx::query("UPDATE prepaid_orders SET invoice_id = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(invoice_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The paid time an organisation has now and later, in order.
pub async fn periods(pool: &PgPool, org_id: Uuid, now: DateTime<Utc>) -> Result<Vec<Period>> {
    let rows = sqlx::query_as::<_, Period>(AssertSqlSafe(format!(
        "SELECT {PERIOD_COLS} FROM prepaid_orders
         WHERE org_id = $1 AND status = 'paid' AND period_end > $2
         ORDER BY period_start"
    )))
    .bind(org_id)
    .bind(now)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// An order as it is locked for settling.
#[derive(sqlx::FromRow)]
struct Locked {
    org_id: Uuid,
    billing_interval: String,
    amount: i64,
    currency: String,
    status: String,
}

/// Mark an order paid, once, and give it its time.
///
/// The time starts now, or when the time that is already paid for ends, so a
/// second purchase never eats into the first. The organisation's row is locked
/// for that reason: two orders of one organisation that settle together must
/// not both start on the same day.
pub async fn settle(
    pool: &PgPool,
    id: Uuid,
    amount: i64,
    currency: &str,
    now: DateTime<Utc>,
) -> Result<Settlement> {
    let mut tx = pool.begin().await?;
    let Some(order) = sqlx::query_as::<_, Locked>(
        "SELECT org_id, billing_interval, amount, currency, status
         FROM prepaid_orders WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(Settlement::Unknown);
    };
    if order.status != "open" {
        return Ok(Settlement::Repeated);
    }
    if order.amount != amount || !order.currency.eq_ignore_ascii_case(currency) {
        return Ok(Settlement::WrongPrice);
    }
    sqlx::query("SELECT id FROM organizations WHERE id = $1 FOR UPDATE")
        .bind(order.org_id)
        .execute(&mut *tx)
        .await?;
    let paid_until: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT max(period_end) FROM prepaid_orders WHERE org_id = $1 AND status = 'paid'",
    )
    .bind(order.org_id)
    .fetch_one(&mut *tx)
    .await?;

    let start = paid_until.map_or(now, |until| until.max(now));
    let end = end_of(start, &order.billing_interval)?;
    let period = sqlx::query_as::<_, Period>(AssertSqlSafe(format!(
        "UPDATE prepaid_orders
         SET status = 'paid', period_start = $2, period_end = $3, updated_at = now()
         WHERE id = $1 RETURNING {PERIOD_COLS}"
    )))
    .bind(id)
    .bind(start)
    .bind(end)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Settlement::Paid {
        org_id: order.org_id,
        period,
    })
}

/// One interval after `start`. A month from 31 January is the last day of
/// February.
fn end_of(start: DateTime<Utc>, interval: &str) -> Result<DateTime<Utc>> {
    let months = match Interval::parse(interval) {
        Some(Interval::Month) => 1,
        Some(Interval::Year) => 12,
        None => {
            return Err(Error::Database(format!(
                "a prepaid order has the interval `{interval}`"
            )))
        }
    };
    start
        .checked_add_months(Months::new(months))
        .ok_or_else(|| Error::Database("the end of a prepaid period is out of range".into()))
}

/// Take back the time of an order whose money was sent back. Answers its
/// organisation, or `None` when nothing changed.
pub async fn refund(pool: &PgPool, id: Uuid) -> Result<Option<Uuid>> {
    let org = sqlx::query_scalar(
        "UPDATE prepaid_orders SET status = 'refunded', updated_at = now()
         WHERE id = $1 AND status <> 'refunded' RETURNING org_id",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(org)
}

/// Claim the organisations whose paid time ends within [`ENDING`], each once.
///
/// Left out: paid time that is followed by more, and an organisation whose card
/// subscription has taken over.
pub async fn claim_ending(pool: &PgPool, now: DateTime<Utc>) -> Result<Vec<Ending>> {
    let rows = sqlx::query_as::<_, Ending>(
        "UPDATE prepaid_orders o SET reminded_at = now()
         WHERE o.status = 'paid' AND o.reminded_at IS NULL
           AND o.period_end > $1 AND o.period_end <= $2
           AND NOT EXISTS (SELECT 1 FROM prepaid_orders later
                           WHERE later.org_id = o.org_id AND later.status = 'paid'
                             AND later.period_end > o.period_end)
           AND NOT EXISTS (SELECT 1 FROM org_billing b
                           WHERE b.org_id = o.org_id AND b.status = ANY($3))
         RETURNING o.id, o.org_id, o.plan_id, o.period_end",
    )
    .bind(now)
    .bind(now + ENDING)
    .bind(PAID_STATUSES)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Give back a claim whose email could not be sent, so the next sweep tries again.
pub async fn release_ending(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE prepaid_orders SET reminded_at = NULL WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_period_is_one_calendar_month_or_year() {
        let at = |y, m, d| Utc.with_ymd_and_hms(y, m, d, 9, 30, 0).unwrap();
        assert_eq!(end_of(at(2027, 1, 4), "month").unwrap(), at(2027, 2, 4));
        assert_eq!(end_of(at(2027, 1, 31), "month").unwrap(), at(2027, 2, 28));
        assert_eq!(end_of(at(2028, 2, 29), "year").unwrap(), at(2029, 2, 28));
        assert!(end_of(at(2027, 1, 4), "week").is_err());
    }
}
