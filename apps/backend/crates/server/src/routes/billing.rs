//! `/api/billing/*`: plans, usage, and Stripe, for the hosted service.
//!
//! Billing is off by default (`MICAFORGE_BILLING_ENABLED`). With it off, the
//! Billing screen still shows what each organisation recorded this month,
//! because "how much am I using" is a fair question on any install, and the
//! limits are the instance-wide `MICAFORGE_MAX_SITES_PER_ORG` they always
//! were. With it on, every organisation is on a configured plan
//! (`MICAFORGE_BILLING_PLANS`) whose site and member limits replace the
//! instance-wide ones, and whose event quota the `meter_usage` job measures
//! against. Stripe is a further step: with `MICAFORGE_STRIPE_SECRET_KEY` and
//! `MICAFORGE_STRIPE_WEBHOOK_SECRET` set, an owner can buy a plan through
//! Stripe Checkout and manage it in Stripe's customer portal, and Stripe's
//! webhook keeps the subscription here in step. Each paid plan has a monthly
//! and a yearly price; either one maps back to its plan.
//!
//! What limits an organisation is its [`billing::Standing`]: an instance
//! admin's organisation is never limited, a beta organisation keeps unlimited
//! use until the grace period ends ([`billing::grace_ends`]), and every other
//! organisation is on its paid plan or the free plan.
//!
//! A plan can also be paid for in advance with crypto: `billing_crypto.rs`.
//!
//! No call to Stripe is made unless both Stripe variables are set and billing
//! is on; a self-hosted install never makes one.
//!
//! ## The webhook
//!
//! `POST /api/billing/webhook` is unauthenticated by necessity and
//! authenticated by signature: `Stripe-Signature: t=<unix>,v1=<hex>`, where
//! `v1` is HMAC-SHA256 keyed with the webhook secret over `"<t>.<raw body>"`,
//! exactly the construction `/api/log/edge` uses. A signature older than five
//! minutes is refused. Each event id is recorded before it is handled, so a
//! redelivery changes nothing, and forgotten again when handling fails, so
//! Stripe's retry gets a second try.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use micaforge_core::config::{BillingPlan, Interval, Pricing, StripeKeys};
use micaforge_core::{Error, Result};
use micaforge_jobs::meter_usage::{self, OVERAGE_POLICY};
use micaforge_store::models::billing::{self, OrgBilling, Standing, SubscriptionState};
use micaforge_store::models::{orgs, prepaid, sites};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use super::billing_crypto::period_json;
use crate::audit::{self, Actor, Entry};
use crate::error::ApiError;
use crate::extract::{AuthUser, ClientAddr};
use crate::response::ok;
use crate::routes::ingest::record_own_event;
use crate::routes::orgs::{authorize_org, ADMIN, OWNER};
use crate::state::AppState;

/// What every handler in this module returns.
pub(super) type ApiResult<T> = std::result::Result<T, ApiError>;

/// Stripe's API root.
const STRIPE_API: &str = "https://api.stripe.com";

/// How far a webhook's signed time may be from now, in seconds. Stripe's own
/// libraries use the same five minutes.
const SIGNATURE_TOLERANCE_SECS: i64 = 300;

/// How stale the cached usage row may be before the screen measures again.
const USAGE_STALE_SECS: i64 = 15 * 60;

/// Every billing route.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/billing", get(overview))
        .route("/api/billing/checkout", post(checkout))
        .route("/api/billing/portal", post(portal))
        .route("/api/billing/webhook", post(webhook))
}

// ---------------------------------------------------------------------------
// Limits, for the routes that create sites and invite people
// ---------------------------------------------------------------------------

/// The most sites an organisation may hold, `0` for no limit.
///
/// With billing on, the organisation's standing decides (a plan with no site
/// limit has none). With billing off, `MICAFORGE_MAX_SITES_PER_ORG` does, as it
/// always has. An instance admin acting is exempt in either case; the callers
/// check.
pub(crate) async fn site_cap(st: &AppState, org_id: Uuid) -> Result<u32> {
    let (standing, _) = billing::standing(&st.pg, &st.cfg, org_id, Utc::now()).await?;
    Ok(standing.site_cap(&st.cfg))
}

/// The most members (pending invitations included) an organisation may have,
/// `0` for no limit. Only a plan sets one.
pub(crate) async fn member_cap(st: &AppState, org_id: Uuid) -> Result<u32> {
    let (standing, _) = billing::standing(&st.pg, &st.cfg, org_id, Utc::now()).await?;
    Ok(standing.member_cap())
}

// ---------------------------------------------------------------------------
// The Billing screen
// ---------------------------------------------------------------------------

/// Which organisation.
#[derive(Debug, Deserialize)]
struct OrgQuery {
    org: Uuid,
}

/// `GET /api/billing?org=…` — the plan, the subscription, this month's usage
/// and the limits. `admin`, because the numbers describe the whole
/// organisation.
async fn overview(
    State(st): State<AppState>,
    auth: AuthUser,
    Query(q): Query<OrgQuery>,
) -> ApiResult<Json<Value>> {
    auth.require_session()?;
    let (org, _) = authorize_org(&st.pg, q.org, auth.user.id, ADMIN).await?;
    let now = Utc::now();
    let (standing, row) = billing::standing(&st.pg, &st.cfg, org.id, now).await?;
    let plan = standing.plan();
    let stripe = st.cfg.stripe_keys().is_some();
    let crypto = st.cfg.turmite().is_some();
    let prepaid = prepaid::periods(&st.pg, org.id, now).await?;

    let (month, _, _) = meter_usage::month_bounds(now);
    let usage = match billing::get_usage(&st.pg, org.id, month).await? {
        Some(fresh) if (now - fresh.measured_at).num_seconds() < USAGE_STALE_SECS => fresh,
        _ => meter_usage::measure(&st.ch, &st.pg, &st.cfg, org.id, now).await?,
    };

    let sites_used = sites::list_for_org(&st.pg, org.id).await?.len();
    let members_used = orgs::list_members(&st.pg, org.id).await?.len();
    let site_max = standing.site_cap(&st.cfg);
    let member_max = standing.member_cap();
    let quota = usage.quota;

    let plans: Vec<Value> = if st.cfg.billing_enabled {
        st.cfg
            .billing_plans
            .iter()
            .map(|p| plan_json(p, stripe || crypto, plan.is_some_and(|c| c.id == p.id)))
            .collect()
    } else {
        Vec::new()
    };

    Ok(ok(json!({
        "enabled": st.cfg.billing_enabled,
        "stripe": stripe,
        "crypto": crypto,
        "standing": standing.as_str(),
        "grace_until": match standing {
            Standing::Grace { until } => Some(until),
            _ => None,
        },
        "plan": plan.map(|p| plan_json(p, stripe || crypto, true)),
        "subscription": row.as_ref().filter(|b| b.status != "none").map(subscription_json),
        "prepaid": prepaid.iter().map(period_json).collect::<Vec<_>>(),
        "payment_failed_at": row.as_ref().and_then(|b| b.payment_failed_at),
        "plans": plans,
        "usage": {
            "month": month.format("%Y-%m").to_string(),
            "events": usage.events,
            "agent_events": usage.agent_events,
            "quota": quota,
            "overage": usage.overage_events,
            "percent": quota.filter(|q| *q > 0).map(|q| usage.events as f64 / q as f64 * 100.0),
            "updated_at": usage.measured_at,
        },
        "limits": {
            "sites": { "used": sites_used, "max": (site_max > 0).then_some(site_max) },
            "members": { "used": members_used, "max": (member_max > 0).then_some(member_max) },
        },
        "overage_policy": OVERAGE_POLICY,
    })))
}

/// One plan on the wire. Amounts are in the currency's minor unit (cents).
fn plan_json(plan: &BillingPlan, payable: bool, current: bool) -> Value {
    let prices = match &plan.pricing {
        Pricing::Free => Value::Null,
        Pricing::Paid {
            currency,
            monthly,
            yearly,
        } => json!({
            "currency": currency,
            "month": monthly.amount,
            "year": yearly.amount,
        }),
    };
    json!({
        "id": plan.id,
        "name": plan.name,
        "events": plan.events,
        "sites": plan.sites,
        "members": plan.members,
        "prices": prices,
        "purchasable": payable && !plan.is_free(),
        "current": current,
    })
}

/// A subscription on the wire. Stripe's ids stay on the server.
fn subscription_json(row: &OrgBilling) -> Value {
    json!({
        "status": row.status,
        "plan_id": row.plan_id,
        "interval": row.billing_interval,
        "current_period_end": row.current_period_end,
        "cancel_at_period_end": row.cancel_at_period_end,
    })
}

// ---------------------------------------------------------------------------
// Checkout and portal
// ---------------------------------------------------------------------------

/// Which plan to buy, billed how often, for which organisation.
#[derive(Debug, Deserialize)]
pub(super) struct CheckoutBody {
    pub(super) org_id: Uuid,
    plan: String,
    pub(super) interval: Interval,
}

impl CheckoutBody {
    /// The configured plan it names.
    pub(super) fn plan<'a>(&self, cfg: &'a micaforge_core::Config) -> Result<&'a BillingPlan> {
        cfg.plan(self.plan.trim())
            .ok_or_else(|| Error::validation("plan", "is not a plan that can be bought"))
    }
}

/// The organisation id, and Stripe, for an owner-only billing action.
async fn owner_and_stripe<'a>(
    st: &'a AppState,
    auth: &AuthUser,
    org_id: Uuid,
) -> Result<(orgs::Organization, &'a StripeKeys)> {
    auth.require_session()?;
    let (org, _) = authorize_org(&st.pg, org_id, auth.user.id, OWNER).await?;
    let keys = st
        .cfg
        .stripe_keys()
        .ok_or_else(|| Error::Conflict("payments are not set up on this install".to_string()))?;
    Ok((org, keys))
}

/// `POST /api/billing/checkout` — start a Stripe Checkout for a plan, and
/// hand the browser the address to go to. Owner only.
async fn checkout(
    State(st): State<AppState>,
    auth: AuthUser,
    ClientAddr(ip): ClientAddr,
    headers: HeaderMap,
    Json(body): Json<CheckoutBody>,
) -> ApiResult<Json<Value>> {
    let (org, keys) = owner_and_stripe(&st, &auth, body.org_id).await?;
    let plan = body.plan(&st.cfg)?;
    let price = plan
        .price(body.interval)
        .ok_or_else(|| Error::validation("plan", "is not a plan that can be bought"))?;
    let existing = billing::get(&st.pg, org.id).await?;
    let now = Utc::now();
    if let Some(last) = prepaid::periods(&st.pg, org.id, now).await?.last() {
        if last.period_end - now > prepaid::ENDING {
            return Err(Error::Conflict(format!(
                "this organisation has paid in advance until {}; a card subscription can start \
                 {} days before that",
                last.period_end.format("%-d %B %Y"),
                prepaid::ENDING.num_days()
            ))
            .into());
        }
    }

    let form = checkout_form(
        &st.cfg.dashboard_url,
        org.id,
        &price.price_id,
        existing
            .as_ref()
            .and_then(|b| b.stripe_customer_id.as_deref()),
        &auth.user.email,
    );
    let session = stripe_post(&st.http, keys, "/v1/checkout/sessions", &form).await?;
    let url = session
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Upstream("stripe: the checkout session has no url".into()))?;

    audit::record(
        &st,
        &auth,
        Entry::new("billing.checkout_started")
            .organisation(&org)
            .meta(json!({ "plan": plan.id, "interval": body.interval.as_str() })),
    )
    .await;
    let props = json!({ "plan": plan.id, "interval": body.interval.as_str(), "method": "card" });
    record_own_event(
        &st,
        &headers,
        ip,
        "checkout_started",
        "/app/settings/billing",
        props,
    )
    .await;
    Ok(ok(json!({ "url": url })))
}

/// The form a Checkout Session is created with.
///
/// The organisation id travels three ways (`client_reference_id`, the
/// session's metadata and the subscription's metadata) because the webhook
/// events that follow carry different objects, and each has to lead back to
/// the organisation without trusting anything the browser touched.
fn checkout_form(
    dashboard: &str,
    org_id: Uuid,
    price_id: &str,
    customer: Option<&str>,
    email: &str,
) -> Vec<(String, String)> {
    let back = format!("{dashboard}/app/settings/billing");
    let mut form = vec![
        ("mode".to_string(), "subscription".to_string()),
        ("line_items[0][price]".to_string(), price_id.to_string()),
        ("line_items[0][quantity]".to_string(), "1".to_string()),
        ("client_reference_id".to_string(), org_id.to_string()),
        ("metadata[org_id]".to_string(), org_id.to_string()),
        (
            "subscription_data[metadata][org_id]".to_string(),
            org_id.to_string(),
        ),
        (
            "success_url".to_string(),
            format!("{back}?billing=success&org={org_id}"),
        ),
        (
            "cancel_url".to_string(),
            format!("{back}?billing=cancelled&org={org_id}"),
        ),
    ];
    match customer {
        Some(id) => form.push(("customer".to_string(), id.to_string())),
        None => form.push(("customer_email".to_string(), email.to_string())),
    }
    form
}

/// Which organisation's portal.
#[derive(Debug, Deserialize)]
struct PortalBody {
    org_id: Uuid,
}

/// `POST /api/billing/portal` — a Stripe customer portal session, where the
/// owner changes the card, the plan or cancels. Owner only.
async fn portal(
    State(st): State<AppState>,
    auth: AuthUser,
    Json(body): Json<PortalBody>,
) -> ApiResult<Json<Value>> {
    let (org, keys) = owner_and_stripe(&st, &auth, body.org_id).await?;
    let customer = billing::get(&st.pg, org.id)
        .await?
        .and_then(|b| b.stripe_customer_id)
        .ok_or_else(|| {
            Error::Conflict("this organisation has not bought a plan yet".to_string())
        })?;
    let form = vec![
        ("customer".to_string(), customer),
        (
            "return_url".to_string(),
            format!("{}/app/settings/billing", st.cfg.dashboard_url),
        ),
    ];
    let session = stripe_post(&st.http, keys, "/v1/billing_portal/sessions", &form).await?;
    let url = session
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Upstream("stripe: the portal session has no url".into()))?;
    Ok(ok(json!({ "url": url })))
}

/// One form-encoded `POST` to Stripe.
///
/// Stripe's message is passed on in the error, never the key: the key is in a
/// header reqwest does not print, and nothing here formats it.
async fn stripe_post(
    http: &reqwest::Client,
    keys: &StripeKeys,
    path: &str,
    form: &[(String, String)],
) -> Result<Value> {
    let response = http
        .post(format!("{STRIPE_API}{path}"))
        .bearer_auth(&keys.secret_key)
        .form(form)
        .send()
        .await
        .map_err(|e| Error::Upstream(format!("stripe: {}", e.without_url())))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|e| Error::Upstream(format!("stripe: unreadable answer: {}", e.without_url())))?;
    if !status.is_success() {
        let message = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("request refused");
        return Err(Error::Upstream(format!(
            "stripe answered {status}: {message}"
        )));
    }
    Ok(body)
}

// ---------------------------------------------------------------------------
// The webhook
// ---------------------------------------------------------------------------

/// Verify a `Stripe-Signature` header against the raw body.
///
/// The header carries `t=<unix seconds>` and one or more `v1=<hex>`; any `v1`
/// matching `HMAC-SHA256(secret, "<t>.<body>")` passes, compared in constant
/// time. A `t` more than [`SIGNATURE_TOLERANCE_SECS`] from `now` fails however
/// good the MAC, so a captured delivery cannot be replayed later.
pub(crate) fn verify_stripe_signature(secret: &str, header: &str, body: &[u8], now: i64) -> bool {
    let mut timestamp: Option<&str> = None;
    let mut candidates: Vec<&str> = Vec::new();
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", value)) => timestamp = Some(value),
            Some(("v1", value)) => candidates.push(value),
            _ => {}
        }
    }
    timestamp.is_some_and(|t| verify_v1(secret, t, candidates.into_iter(), body, now))
}

/// True when one of the hex signatures is HMAC-SHA256 of `"<t>.<body>"`, and `t`
/// is no more than [`SIGNATURE_TOLERANCE_SECS`] from `now`.
pub(super) fn verify_v1<'a>(
    secret: &str,
    t: &str,
    mut candidates: impl Iterator<Item = &'a str>,
    body: &[u8],
    now: i64,
) -> bool {
    let Ok(seconds) = t.parse::<i64>() else {
        return false;
    };
    if (now - seconds).abs() > SIGNATURE_TOLERANCE_SECS {
        return false;
    }

    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(t.as_bytes());
    mac.update(b".");
    mac.update(body);
    let expected = hex::encode(mac.finalize().into_bytes());
    candidates.any(|v1| bool::from(v1.as_bytes().ct_eq(expected.as_bytes())))
}

/// `POST /api/billing/webhook` — Stripe telling us what changed.
async fn webhook(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let Some(keys) = st.cfg.stripe_keys() else {
        return Err(Error::not_found("billing").into());
    };
    let signature = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !verify_stripe_signature(
        &keys.webhook_secret,
        signature,
        &body,
        Utc::now().timestamp(),
    ) {
        return Err(Error::Unauthorized("the Stripe signature does not verify".into()).into());
    }

    let event: Value = serde_json::from_slice(&body)
        .map_err(|_| Error::BadRequest("the event is not JSON".into()))?;
    let id = event.get("id").and_then(Value::as_str).unwrap_or("");
    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() || kind.is_empty() {
        return Err(Error::BadRequest("the event has no id or type".into()).into());
    }
    if !billing::record_stripe_event(&st.pg, id, kind).await? {
        return Ok(ok(json!({ "received": true, "duplicate": true })));
    }

    let object = event
        .pointer("/data/object")
        .cloned()
        .unwrap_or(Value::Null);
    if let Err(e) = handle_event(&st, kind, &object).await {
        // Forget it, so Stripe's retry is handled rather than skipped.
        billing::forget_stripe_event(&st.pg, id).await?;
        tracing::error!(event = id, kind, error = %e, "a Stripe event could not be handled");
        return Err(e.into());
    }
    Ok(ok(json!({ "received": true })))
}

/// Apply one verified event.
async fn handle_event(st: &AppState, kind: &str, object: &Value) -> Result<()> {
    match kind {
        "checkout.session.completed" => {
            let org = object
                .get("client_reference_id")
                .and_then(Value::as_str)
                .or_else(|| object.pointer("/metadata/org_id").and_then(Value::as_str))
                .and_then(|s| s.parse::<Uuid>().ok());
            let customer = object.get("customer").and_then(Value::as_str);
            if let (Some(org), Some(customer)) = (org, customer) {
                // The organisation may have been deleted while its owner was at
                // Stripe; there is nothing to attach the customer to then.
                if orgs::get(&st.pg, org).await.is_ok() {
                    billing::set_customer(&st.pg, org, customer).await?;
                }
            }
            Ok(())
        }
        "customer.subscription.created"
        | "customer.subscription.updated"
        | "customer.subscription.deleted" => {
            let Some(org_id) = org_of(st, object).await? else {
                tracing::warn!(
                    kind,
                    "a subscription event names no organisation this install knows"
                );
                return Ok(());
            };
            let mut state = subscription_state(&st.cfg, object);
            if kind == "customer.subscription.deleted" {
                state.status = "canceled".to_string();
                state.plan_id = None;
                state.interval = None;
            }
            let before = billing::get(&st.pg, org_id).await?;
            let after = billing::apply_subscription(&st.pg, org_id, &state).await?;
            audit::record_as(
                st,
                Actor::system("Stripe"),
                Entry::new("billing.subscription_changed")
                    .org(org_id)
                    .target("subscription", org_id, &after.status)
                    .before(
                        before
                            .as_ref()
                            .map(subscription_json)
                            .unwrap_or(Value::Null),
                    )
                    .after(subscription_json(&after)),
            )
            .await;
            Ok(())
        }
        "invoice.paid" => {
            if let Some(org_id) = org_of(st, object).await? {
                billing::clear_payment_failed(&st.pg, org_id).await?;
            }
            Ok(())
        }
        "invoice.payment_failed" => {
            let Some(org_id) = org_of(st, object).await? else {
                return Ok(());
            };
            billing::mark_payment_failed(&st.pg, org_id).await?;
            audit::record_as(
                st,
                Actor::system("Stripe"),
                Entry::new("billing.payment_failed").org(org_id).target(
                    "subscription",
                    org_id,
                    "payment failed",
                ),
            )
            .await;
            notify_payment_failed(st, org_id).await;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The organisation an object belongs to: its own metadata first, then the
/// customer it names.
async fn org_of(st: &AppState, object: &Value) -> Result<Option<Uuid>> {
    let from_metadata = object
        .pointer("/metadata/org_id")
        .or_else(|| object.pointer("/subscription_details/metadata/org_id"))
        .or_else(|| object.pointer("/parent/subscription_details/metadata/org_id"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<Uuid>().ok());
    if let Some(org) = from_metadata {
        if orgs::get(&st.pg, org).await.is_ok() {
            return Ok(Some(org));
        }
    }
    match object.get("customer").and_then(Value::as_str) {
        Some(customer) => Ok(billing::find_by_customer(&st.pg, customer)
            .await?
            .map(|b| b.org_id)),
        None => Ok(None),
    }
}

/// A Stripe subscription object, read into what this install keeps.
///
/// The period end moved from the subscription to its items in newer API
/// versions, so both places are read.
fn subscription_state(cfg: &micaforge_core::Config, object: &Value) -> SubscriptionState {
    let price = object
        .pointer("/items/data/0/price/id")
        .and_then(Value::as_str);
    let period_end = object
        .get("current_period_end")
        .or_else(|| object.pointer("/items/data/0/current_period_end"))
        .and_then(Value::as_i64)
        .and_then(|s| DateTime::from_timestamp(s, 0));
    let status = object
        .get("status")
        .and_then(Value::as_str)
        .filter(|s| {
            [
                "incomplete",
                "incomplete_expired",
                "trialing",
                "active",
                "past_due",
                "canceled",
                "unpaid",
                "paused",
            ]
            .contains(s)
        })
        .unwrap_or("incomplete");
    let bought = price.and_then(|p| cfg.plan_for_price(p));
    SubscriptionState {
        plan_id: bought.map(|(plan, _)| plan.id.clone()),
        interval: bought.map(|(_, interval)| interval),
        customer_id: object
            .get("customer")
            .and_then(Value::as_str)
            .map(str::to_string),
        subscription_id: object.get("id").and_then(Value::as_str).map(str::to_string),
        status: status.to_string(),
        current_period_end: period_end,
        cancel_at_period_end: object
            .get("cancel_at_period_end")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

/// Mail the owner about a failed payment. A mail failure is logged; the
/// webhook still succeeds, because the state change it records has happened.
async fn notify_payment_failed(st: &AppState, org_id: Uuid) {
    let Ok(org) = orgs::get(&st.pg, org_id).await else {
        return;
    };
    let Ok(owner) = micaforge_store::models::users::get(&st.pg, org.owner_id).await else {
        return;
    };
    let plan = billing::get(&st.pg, org_id)
        .await
        .ok()
        .flatten()
        .and_then(|b| b.plan_id)
        .and_then(|id| st.cfg.plan(&id).map(|p| p.name.clone()))
        .unwrap_or_else(|| "current".to_string());
    let notice = micaforge_mail::templates::PaymentFailed {
        org: org.name,
        plan,
        link: format!("{}/app/settings/billing", st.cfg.dashboard_url),
    };
    if let Err(e) = st.mailer.send_payment_failed(&owner.email, &notice).await {
        tracing::warn!(org = %org_id, error = %e, "the payment-failed email could not be sent");
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Computed outside this code, with
    /// `printf '%s' '1700000000.{body}' | openssl dgst -sha256 -hmac 'whsec_micaforge_test_secret'`.
    const VECTOR_SECRET: &str = "whsec_micaforge_test_secret";
    const VECTOR_BODY: &str = r#"{"id":"evt_test_1","type":"invoice.payment_failed"}"#;
    const VECTOR_V1: &str = "7488a779035c23c0b81c3e44d51d150c8941bf48f746951a0fcbed6006045f80";

    #[test]
    fn a_signature_from_the_reference_tool_verifies() {
        let header = format!("t=1700000000,v1={VECTOR_V1}");
        assert!(verify_stripe_signature(
            VECTOR_SECRET,
            &header,
            VECTOR_BODY.as_bytes(),
            1_700_000_100
        ));
        // Stripe sends a v0 and several v1 entries during a secret roll; any
        // matching v1 is enough.
        let rolled = format!("t=1700000000,v0=deadbeef,v1=0000,v1={VECTOR_V1}");
        assert!(verify_stripe_signature(
            VECTOR_SECRET,
            &rolled,
            VECTOR_BODY.as_bytes(),
            1_700_000_000
        ));
    }

    #[test]
    fn a_tampered_stale_or_malformed_signature_fails() {
        let header = format!("t=1700000000,v1={VECTOR_V1}");
        let body = VECTOR_BODY.as_bytes();
        // Another body.
        assert!(!verify_stripe_signature(
            VECTOR_SECRET,
            &header,
            b"{}",
            1_700_000_000
        ));
        // Another secret.
        assert!(!verify_stripe_signature(
            "whsec_other",
            &header,
            body,
            1_700_000_000
        ));
        // Too old, and too far in the future.
        assert!(!verify_stripe_signature(
            VECTOR_SECRET,
            &header,
            body,
            1_700_000_301
        ));
        assert!(!verify_stripe_signature(
            VECTOR_SECRET,
            &header,
            body,
            1_699_999_699
        ));
        // A different `t` than the one signed.
        let moved = format!("t=1700000001,v1={VECTOR_V1}");
        assert!(!verify_stripe_signature(
            VECTOR_SECRET,
            &moved,
            body,
            1_700_000_001
        ));
        // Only the v0 scheme, or nothing usable at all.
        let v0 = format!("t=1700000000,v0={VECTOR_V1}");
        assert!(!verify_stripe_signature(
            VECTOR_SECRET,
            &v0,
            body,
            1_700_000_000
        ));
        assert!(!verify_stripe_signature(
            VECTOR_SECRET,
            "",
            body,
            1_700_000_000
        ));
        assert!(!verify_stripe_signature(
            VECTOR_SECRET,
            &format!("v1={VECTOR_V1}"),
            body,
            1_700_000_000
        ));
    }

    pub(crate) fn cfg(enabled: bool) -> micaforge_core::Config {
        micaforge_core::Config {
            billing_enabled: enabled,
            billing_plans: micaforge_core::config::parse_billing_plans(
                r#"[{"id":"free","name":"Free","events":10000,"sites":2,"members":2},
                    {"id":"growth","name":"Growth","events":1000000,"sites":50,"members":10,
                     "currency":"usd",
                     "monthly":{"price_id":"price_gm","amount":4900},
                     "yearly":{"price_id":"price_gy","amount":49000}}]"#,
            )
            .unwrap(),
            max_sites_per_org: 7,
            ..crate::routes::tests::cfg()
        }
    }

    #[test]
    fn checkout_carries_the_organisation_three_ways_and_returns_to_billing() {
        let org = Uuid::from_u128(42);
        let form = checkout_form(
            "https://app.example.com",
            org,
            "price_1",
            None,
            "o@example.com",
        );
        let get = |k: &str| {
            form.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("mode"), Some("subscription"));
        assert_eq!(get("line_items[0][price]"), Some("price_1"));
        assert_eq!(get("client_reference_id"), Some(org.to_string().as_str()));
        assert_eq!(get("metadata[org_id]"), Some(org.to_string().as_str()));
        assert_eq!(
            get("subscription_data[metadata][org_id]"),
            Some(org.to_string().as_str())
        );
        assert_eq!(get("customer_email"), Some("o@example.com"));
        assert!(get("success_url")
            .unwrap()
            .starts_with("https://app.example.com/app/settings/billing?billing=success"));

        // A known customer is reused rather than a second one created.
        let again = checkout_form(
            "https://app.example.com",
            org,
            "price_1",
            Some("cus_1"),
            "o@example.com",
        );
        assert!(again.iter().any(|(k, v)| k == "customer" && v == "cus_1"));
        assert!(!again.iter().any(|(k, _)| k == "customer_email"));
    }

    #[test]
    fn checkout_takes_an_interval_and_the_free_plan_has_no_price() {
        let cfg = cfg(true);
        let growth = cfg.plan("growth").unwrap();
        assert_eq!(growth.price(Interval::Month).unwrap().price_id, "price_gm");
        assert_eq!(growth.price(Interval::Year).unwrap().price_id, "price_gy");
        assert!(cfg.plan("free").unwrap().price(Interval::Month).is_none());

        let body: CheckoutBody = serde_json::from_value(json!({
            "org_id": Uuid::from_u128(1), "plan": "growth", "interval": "year"
        }))
        .unwrap();
        assert_eq!(body.interval, Interval::Year);
        for bad in [json!("weekly"), Value::Null] {
            assert!(serde_json::from_value::<CheckoutBody>(json!({
                "org_id": Uuid::from_u128(1), "plan": "growth", "interval": bad
            }))
            .is_err());
        }
    }

    #[test]
    fn a_subscription_object_maps_either_price_to_its_plan_and_interval() {
        let cfg = cfg(true);
        let state = subscription_state(
            &cfg,
            &json!({
                "id": "sub_1",
                "customer": "cus_1",
                "status": "active",
                "cancel_at_period_end": true,
                "items": { "data": [{ "price": { "id": "price_gy" }, "current_period_end": 1_800_000_000 }] }
            }),
        );
        assert_eq!(state.plan_id.as_deref(), Some("growth"));
        assert_eq!(state.interval, Some(Interval::Year));
        assert_eq!(state.status, "active");
        assert!(state.cancel_at_period_end);
        assert_eq!(state.current_period_end.unwrap().timestamp(), 1_800_000_000);

        let monthly = subscription_state(
            &cfg,
            &json!({ "status": "active", "items": { "data": [{ "price": { "id": "price_gm" } }] } }),
        );
        assert_eq!(monthly.plan_id.as_deref(), Some("growth"));
        assert_eq!(monthly.interval, Some(Interval::Month));

        // An unknown price is no plan, and an unknown status is not trusted.
        let odd = subscription_state(
            &cfg,
            &json!({ "status": "glorious", "items": { "data": [{ "price": { "id": "price_x" } }] } }),
        );
        assert!(odd.plan_id.is_none());
        assert!(odd.interval.is_none());
        assert_eq!(odd.status, "incomplete");
    }

    fn row(plan: Option<&str>, status: &str) -> OrgBilling {
        OrgBilling {
            org_id: Uuid::from_u128(1),
            plan_id: plan.map(str::to_string),
            stripe_customer_id: None,
            stripe_subscription_id: None,
            status: status.to_string(),
            billing_interval: None,
            current_period_end: None,
            cancel_at_period_end: false,
            payment_failed_at: None,
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn beta_organisations_keep_unlimited_use_for_30_days_after_launch() {
        let cfg = cfg(true);
        let launch = billing::launch();
        let ends = billing::grace_ends();
        assert_eq!(ends - launch, chrono::Duration::days(30));
        let beta = launch - chrono::Duration::days(60);
        let new = launch + chrono::Duration::days(1);
        let standing = |row: Option<&OrgBilling>, created, admin, now| {
            billing::standing_of(&cfg, row, &[], created, admin, now)
        };

        // A beta organisation, unsubscribed: unlimited until the grace ends.
        let during = standing(None, beta, false, ends - chrono::Duration::seconds(1));
        assert_eq!(during, Standing::Grace { until: ends });
        assert_eq!(during.quota(), None);
        assert_eq!(during.member_cap(), 0);
        assert_eq!(
            during.site_cap(&cfg),
            7,
            "the instance-wide cap, as in the beta"
        );

        // Then the free plan.
        let after = standing(None, beta, false, ends);
        assert_eq!(after.plan().unwrap().id, "free");
        assert_eq!(after.quota(), Some(10_000));
        assert_eq!(after.site_cap(&cfg), 2);
        assert_eq!(after.member_cap(), 2);

        // An organisation made at or after launch starts on the free plan.
        assert_eq!(standing(None, new, false, new).plan().unwrap().id, "free");
        assert_eq!(
            standing(None, launch, false, launch).plan().unwrap().id,
            "free"
        );

        // Subscribing during the grace puts the paid plan in force at once.
        let paid = row(Some("growth"), "active");
        assert_eq!(
            standing(Some(&paid), beta, false, launch)
                .plan()
                .unwrap()
                .id,
            "growth"
        );
        // A lapsed subscription after the grace is the free plan.
        let lapsed = row(Some("growth"), "canceled");
        assert_eq!(
            standing(Some(&lapsed), beta, false, ends)
                .plan()
                .unwrap()
                .id,
            "free"
        );
    }

    #[test]
    fn admins_organisations_are_never_limited_and_billing_off_is_unbilled() {
        let cfg = cfg(true);
        let later = billing::grace_ends() + chrono::Duration::days(400);
        let exempt = billing::standing_of(&cfg, None, &[], later, true, later);
        assert_eq!(exempt, Standing::Exempt);
        assert_eq!(exempt.quota(), None);
        assert_eq!(exempt.site_cap(&cfg), 0);
        assert_eq!(exempt.member_cap(), 0);

        let off = cfg_off();
        let unbilled = billing::standing_of(&off, None, &[], later, false, later);
        assert_eq!(unbilled, Standing::Unbilled);
        assert_eq!(unbilled.quota(), None);
        assert_eq!(unbilled.site_cap(&off), 7);
    }

    #[test]
    fn prepaid_time_puts_its_plan_in_force_until_it_ends() {
        let cfg = cfg(true);
        let start = billing::grace_ends() + chrono::Duration::days(10);
        let end = start + chrono::Duration::days(30);
        let prepaid = [prepaid::Period {
            plan_id: "growth".into(),
            billing_interval: "month".into(),
            period_start: start,
            period_end: end,
        }];
        let plan = |row: Option<&OrgBilling>, now| {
            billing::standing_of(&cfg, row, &prepaid, start, false, now)
                .plan()
                .unwrap()
                .id
                .clone()
        };
        let second = chrono::Duration::seconds(1);
        assert_eq!(plan(None, start - second), "free");
        assert_eq!(plan(None, start), "growth");
        assert_eq!(plan(None, end - second), "growth");
        assert_eq!(plan(None, end), "free");
        // An old card subscription that ended does not hide it.
        assert_eq!(
            plan(Some(&row(Some("growth"), "canceled")), start),
            "growth"
        );
    }

    fn cfg_off() -> micaforge_core::Config {
        cfg(false)
    }

    #[test]
    fn a_paid_plan_goes_on_the_wire_with_both_prices() {
        let cfg = cfg(true);
        let growth = plan_json(cfg.plan("growth").unwrap(), true, false);
        assert_eq!(
            growth["prices"],
            json!({ "currency": "usd", "month": 4900, "year": 49000 })
        );
        assert_eq!(growth["purchasable"], json!(true));
        let free = plan_json(cfg.plan("free").unwrap(), true, true);
        assert_eq!(free["prices"], Value::Null);
        assert_eq!(free["purchasable"], json!(false));
    }
}
