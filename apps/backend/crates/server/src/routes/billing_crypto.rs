//! `/api/billing/crypto/*`: a plan paid for in advance, with crypto, through the
//! operator's own [Turmite](https://turmite.com) server.
//!
//! A crypto payment cannot renew by itself, so the owner buys a month or a year,
//! and the organisation is on that plan until the time ends
//! ([`micaforge_store::models::prepaid`]). Buying again adds time after the time
//! that is already paid for.
//!
//! The checkout writes an order, asks Turmite for an invoice with the order's
//! id, and sends the browser to the invoice page, where the customer picks the
//! coin. Only the webhook changes the plan: Turmite signs it, `finished` is the
//! one status that means the money is there, and an order settles once, so a
//! repeated delivery changes nothing. The way back to the Billing screen proves
//! nothing.
//!
//! No call is made unless billing is on and all three `MICAFORGE_TURMITE_*`
//! variables are set.

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use chrono::Utc;
use micaforge_core::config::{BillingPlan, Interval, Pricing, Turmite};
use micaforge_core::{Config, Error, Result};
use micaforge_mail::templates::Prepaid;
use micaforge_store::models::prepaid::{self, NewOrder, Period, Settlement};
use micaforge_store::models::{billing, orgs, users};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::billing::{verify_v1, ApiResult, CheckoutBody};
use crate::audit::{self, Actor, Entry};
use crate::extract::{AuthUser, ClientAddr};
use crate::response::ok;
use crate::routes::ingest::record_own_event;
use crate::routes::orgs::{authorize_org, OWNER};
use crate::state::AppState;

/// How long Turmite may take to make an invoice.
const TIMEOUT: Duration = Duration::from_secs(20);

/// Both routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/billing/crypto/checkout", post(checkout))
        .route("/api/billing/crypto/webhook", post(webhook))
}

/// `POST /api/billing/crypto/checkout` — order a plan for one month or one year,
/// and hand the browser the invoice page. Owner only.
async fn checkout(
    State(st): State<AppState>,
    auth: AuthUser,
    ClientAddr(ip): ClientAddr,
    headers: HeaderMap,
    Json(body): Json<CheckoutBody>,
) -> ApiResult<Json<Value>> {
    auth.require_session()?;
    let (org, _) = authorize_org(&st.pg, body.org_id, auth.user.id, OWNER).await?;
    let gateway = st.cfg.turmite().ok_or_else(|| {
        Error::Conflict("crypto payments are not set up on this install".to_string())
    })?;
    let plan = body.plan(&st.cfg)?;
    let (amount, currency) = price_of(plan, body.interval)?;

    let row = billing::get(&st.pg, org.id).await?;
    if billing::paid_plan(&st.cfg, row.as_ref()).is_some() {
        return Err(Error::Conflict(
            "this organisation pays for its plan by card; cancel that in Manage billing first"
                .to_string(),
        )
        .into());
    }

    let sale = NewOrder {
        org_id: org.id,
        plan_id: &plan.id,
        interval: body.interval,
        amount,
        currency,
    };
    let order = prepaid::create(&st.pg, sale).await?;
    let request = invoice_request(&st.cfg, order, &sale, &plan.name);
    let invoice = create_invoice(&st.http, gateway, &request).await?;
    prepaid::set_invoice(&st.pg, order, &invoice.id).await?;

    audit::record(
        &st,
        &auth,
        Entry::new("billing.checkout_started")
            .organisation(&org)
            .meta(json!({
                "plan": plan.id,
                "interval": body.interval.as_str(),
                "method": "crypto",
            })),
    )
    .await;
    let props = json!({ "plan": plan.id, "interval": body.interval.as_str(), "method": "crypto" });
    record_own_event(
        &st,
        &headers,
        ip,
        "checkout_started",
        "/app/settings/billing",
        props,
    )
    .await;
    Ok(ok(json!({ "url": invoice.invoice_url })))
}

/// A paid plan's price at an interval, in minor units, and its currency.
fn price_of(plan: &BillingPlan, interval: Interval) -> Result<(i64, &str)> {
    let refused = || Error::validation("plan", "is not a plan that can be bought");
    let Pricing::Paid { currency, .. } = &plan.pricing else {
        return Err(refused());
    };
    let price = plan.price(interval).ok_or_else(refused)?;
    let amount = i64::try_from(price.amount).map_err(|_| refused())?;
    Ok((amount, currency))
}

/// `4900` as `49.00`, the way Turmite takes a price.
fn price_text(minor: i64) -> String {
    format!("{}.{:02}", minor / 100, minor % 100)
}

/// A decimal price as minor units. `None` when it has a part of a cent or is
/// not a plain decimal.
fn minor_units(price: &str) -> Option<i64> {
    let (whole, part) = price.split_once('.').unwrap_or((price, ""));
    let part = part.trim_end_matches('0');
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(part) || part.len() > 2 {
        return None;
    }
    let cents: i64 = format!("{part:0<2}").parse().ok()?;
    whole
        .parse::<i64>()
        .ok()?
        .checked_mul(100)?
        .checked_add(cents)
}

/// The invoice Turmite is asked for.
fn invoice_request(cfg: &Config, order: Uuid, sale: &NewOrder<'_>, plan_name: &str) -> Value {
    let back = format!("{}/app/settings/billing", cfg.dashboard_url);
    let org_id = sale.org_id;
    json!({
        "price_amount": price_text(sale.amount),
        "price_currency": sale.currency,
        "order_id": order,
        "order_description": format!("Micaforge {plan_name}, one {}", sale.interval.as_str()),
        "ipn_callback_url": format!("{}/api/billing/crypto/webhook", cfg.public_url),
        "success_url": format!("{back}?billing=crypto&org={org_id}"),
        "cancel_url": format!("{back}?billing=cancelled&org={org_id}"),
    })
}

/// The two fields of Turmite's invoice this install uses.
#[derive(Debug, Deserialize)]
struct Invoice {
    id: String,
    invoice_url: String,
}

/// Ask Turmite for an invoice. The API key is in a header reqwest does not
/// print, and Turmite's own message is passed on.
async fn create_invoice(
    http: &reqwest::Client,
    gateway: &Turmite,
    request: &Value,
) -> Result<Invoice> {
    let response = http
        .post(format!("{}/v1/invoice", gateway.base_url))
        .header("x-api-key", &gateway.api_key)
        .timeout(TIMEOUT)
        .json(request)
        .send()
        .await
        .map_err(|e| Error::Upstream(format!("turmite: {}", e.without_url())))?;
    let status = response.status();
    if !status.is_success() {
        let body: Value = response.json().await.unwrap_or(Value::Null);
        let message = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("request refused");
        return Err(Error::Upstream(format!(
            "turmite answered {status}: {message}"
        )));
    }
    response
        .json()
        .await
        .map_err(|e| Error::Upstream(format!("turmite: unreadable answer: {}", e.without_url())))
}

/// The fields of Turmite's payment object that decide an order.
#[derive(Debug, Deserialize)]
struct Payment {
    payment_status: String,
    order_id: Option<String>,
    price_amount: Value,
    price_currency: String,
}

/// `POST /api/billing/crypto/webhook` — Turmite telling us what a payment did.
///
/// `x-turmite-signature` is `v1=<hex HMAC-SHA256 of "<x-turmite-timestamp>.<raw
/// body>">`, keyed with the project's IPN secret.
async fn webhook(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let Some(gateway) = st.cfg.turmite() else {
        return Err(Error::not_found("billing").into());
    };
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let signed = verify_v1(
        &gateway.ipn_secret,
        header("x-turmite-timestamp").unwrap_or(""),
        header("x-turmite-signature")
            .and_then(|s| s.strip_prefix("v1="))
            .into_iter(),
        &body,
        Utc::now().timestamp(),
    );
    if !signed {
        return Err(Error::Unauthorized("the Turmite signature does not verify".into()).into());
    }
    let payment: Payment = serde_json::from_slice(&body)
        .map_err(|_| Error::BadRequest("the body is not a payment".into()))?;
    // An order id of another shape is a payment somebody made by hand in the
    // same Turmite project. It is not ours to act on.
    let Some(order) = payment.order_id.as_deref().and_then(|s| s.parse().ok()) else {
        return Ok(ok(json!({ "received": true })));
    };
    match payment.payment_status.as_str() {
        "finished" => finished(&st, order, &payment).await?,
        "refunded" => refunded(&st, order).await?,
        _ => {}
    }
    Ok(ok(json!({ "received": true })))
}

/// The money is there: give the organisation its time.
async fn finished(st: &AppState, order: Uuid, payment: &Payment) -> Result<()> {
    let price = match &payment.price_amount {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let settled = match minor_units(&price) {
        Some(amount) => {
            let currency = &payment.price_currency;
            prepaid::settle(&st.pg, order, amount, currency, Utc::now()).await?
        }
        None => Settlement::WrongPrice,
    };
    match settled {
        Settlement::Paid { org_id, period } => {
            audit::record_as(
                st,
                Actor::system("Turmite"),
                Entry::new("billing.prepaid_paid")
                    .org(org_id)
                    .target("order", order, "paid")
                    .after(period_json(&period)),
            )
            .await;
            send_receipt(st, org_id, &period).await;
            Ok(())
        }
        Settlement::Repeated => Ok(()),
        Settlement::Unknown => {
            tracing::warn!(%order, "a crypto payment is for an order this install does not have");
            Ok(())
        }
        // Not acknowledged, so the delivery shows as failed in Turmite and an
        // operator sees it there too.
        Settlement::WrongPrice => {
            tracing::error!(%order, "a crypto payment has another price than its order");
            Err(Error::Conflict(
                "the price of the payment is not the price of the order".into(),
            ))
        }
    }
}

/// The operator sent the money back: the time goes too.
async fn refunded(st: &AppState, order: Uuid) -> Result<()> {
    if let Some(org_id) = prepaid::refund(&st.pg, order).await? {
        audit::record_as(
            st,
            Actor::system("Turmite"),
            Entry::new("billing.prepaid_refunded")
                .org(org_id)
                .target("order", order, "refunded"),
        )
        .await;
    }
    Ok(())
}

/// Paid time on the wire.
pub(super) fn period_json(period: &Period) -> Value {
    json!({
        "plan_id": period.plan_id,
        "interval": period.billing_interval,
        "starts_at": period.period_start,
        "ends_at": period.period_end,
    })
}

/// Mail the owner a receipt. A mail failure is logged: the payment has been
/// applied, and the Billing screen shows it.
async fn send_receipt(st: &AppState, org_id: Uuid, period: &Period) {
    let sent = async {
        let org = orgs::get(&st.pg, org_id).await?;
        let owner = users::get(&st.pg, org.owner_id).await?;
        let notice = Prepaid {
            org: org.name,
            plan: st
                .cfg
                .plan(&period.plan_id)
                .map_or_else(|| period.plan_id.clone(), |p| p.name.clone()),
            until: period.period_end,
            link: format!("{}/app/settings/billing", st.cfg.dashboard_url),
        };
        st.mailer.send_prepaid_receipt(&owner.email, &notice).await
    }
    .await;
    if let Err(e) = sent {
        tracing::warn!(org = %org_id, error = %e, "the crypto receipt could not be sent");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_goes_out_and_comes_back_as_the_same_cents() {
        for minor in [1, 99, 100, 1_900, 4_905, 149_000] {
            assert_eq!(minor_units(&price_text(minor)), Some(minor));
        }
        // Turmite sends a JSON number, which has no fixed number of decimals.
        for (text, minor) in [("19", 1_900), ("19.0", 1_900), ("19.5", 1_950), ("0.1", 10)] {
            assert_eq!(minor_units(text), Some(minor));
        }
        for bad in ["", "19.001", "-19", "1e3", "19,00", ".5", "null"] {
            assert_eq!(minor_units(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_invoice_names_the_order_and_where_to_report() {
        let cfg = Config {
            public_url: "https://api.example.com".into(),
            dashboard_url: "https://example.com".into(),
            ..crate::routes::billing::tests::cfg(true)
        };
        assert!(price_of(cfg.plan("free").unwrap(), Interval::Month).is_err());
        let growth = cfg.plan("growth").unwrap();
        let (amount, currency) = price_of(growth, Interval::Year).unwrap();
        assert_eq!((amount, currency), (49_000, "usd"));

        let order = Uuid::from_u128(7);
        let sale = NewOrder {
            org_id: Uuid::from_u128(1),
            plan_id: "growth",
            interval: Interval::Year,
            amount,
            currency,
        };
        let request = invoice_request(&cfg, order, &sale, &growth.name);
        assert_eq!(request["price_amount"], json!("490.00"));
        assert_eq!(request["order_id"], json!(order));
        assert_eq!(
            request["order_description"],
            json!("Micaforge Growth, one year")
        );
        assert_eq!(
            request["ipn_callback_url"],
            json!("https://api.example.com/api/billing/crypto/webhook")
        );
    }
}
