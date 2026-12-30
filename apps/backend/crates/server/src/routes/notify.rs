//! `/api/alerts/*` and `/api/reports/*` — the two ways Micaforge reaches out.
//!
//! An **alert** is conditional and fires when something crosses a threshold. A
//! **report** is scheduled and goes out whether or not anything happened. They
//! share a `channels` document and nothing else.
//!
//! ## Configuration is completed here, not guessed later
//!
//! `alerts.config` is opaque jsonb, and the worker that evaluates it runs hours
//! later with nobody watching. A config that is missing a threshold would leave
//! the worker choosing one, and an alert whose threshold was invented by a
//! default buried in a job module is an alert nobody can reason about. So
//! [`complete_config`] fills every field this kind needs, at write time, and
//! stores the completed document. What the operator sees on the screen is
//! exactly what will be evaluated.
//!
//! ## Channels are validated against the same parser the worker uses
//!
//! [`micaforge_jobs::notify::Channels`] reads these documents leniently, because
//! a typo should cost one channel and not the whole alert. That leniency is
//! right at delivery time and wrong at write time: a webhook URL with a typo
//! would be silently dropped and the operator would believe it was configured.
//! So the same parser runs here, and anything it *cannot* see is refused.
//!
//! A Telegram channel's bot token is sealed here, at write time
//! ([`micaforge_jobs::notify::seal_telegram_token`]), and the plaintext never
//! reaches Postgres. A document read back carries the sealed form, and sending
//! it back unchanged keeps the token; sending a new `bot_token` replaces it.
//!
//! A webhook is additionally put through [`micaforge_jobs::fetch::guard_url`],
//! which refuses a private address. Without it, "send my alerts to this URL"
//! would be a request-forgery primitive pointed at whatever the host can reach.
//! The test send goes out through [`micaforge_jobs::outbound::post_json`], which
//! repeats that check on every redirect hop and every resolved address, and its
//! result says only what kind of failure happened: "could not connect", "timed
//! out", "non-2xx status 500". Handing back the client library's error text
//! would turn the test button into a port scanner for the server's network.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use micaforge_core::{new_id, Config, Error, Result};
use micaforge_jobs::check_alerts::AlertConfig;
use micaforge_jobs::notify::{self as channels_doc, Channels};
use micaforge_jobs::outbound::{self, FailureKind};
use micaforge_store::models::{alerts, goals};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::audit::{self, Entry};
use crate::error::ApiError;
use crate::extract::{AuthUser, SiteAccess};
use crate::response::ok;
use crate::routes::orgs::{clean_email, require_at_least, MEMBER, VIEWER};
use crate::routes::sites::authorize_site;
use crate::state::AppState;

/// What every handler in this module returns.
///
/// `micaforge_core::Result` is a one-parameter alias, so the two-parameter form
/// has to be spelled out somewhere; naming it once here keeps `Result<T>` free
/// to mean the core alias in the helpers below, which is what they all use.
type ApiResult<T> = std::result::Result<T, ApiError>;

/// Every alert kind, from `docs/CONTRACT.md` §2.
///
/// The last two are the wedge: a crawl surge, and a URL whose agent traffic
/// climbed while answer-engine arrivals did not.
const ALERT_KINDS: &[&str] = &[
    "spike",
    "drop",
    "goal",
    "error",
    "agent_surge",
    "citation_gap",
];

/// Every report cadence.
const CADENCES: &[&str] = &["daily", "weekly", "monthly"];

/// Shortest cooldown an alert may have, in minutes.
///
/// Five. An alert that can fire every minute is a pager nobody will keep
/// carrying, and muting it is how a real incident gets missed.
const MIN_COOLDOWN_MINUTES: i64 = 5;

/// Longest cooldown, in minutes. A week.
const MAX_COOLDOWN_MINUTES: i64 = 7 * 24 * 60;

/// Default cooldown when the operator does not choose one.
const DEFAULT_COOLDOWN_MINUTES: i64 = 60;

/// How many addresses one alert or report may name.
const MAX_RECIPIENTS: usize = 50;

/// How long a test webhook may take before it is called a failure.
const TEST_WEBHOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// Every alert and scheduled-report route.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/alerts", get(list_alerts).post(create_alert))
        .route(
            "/api/alerts/{id}",
            get(get_alert).patch(update_alert).delete(delete_alert),
        )
        .route("/api/alerts/{id}/test", post(test_alert))
        .route("/api/reports", get(list_reports).post(create_report))
        .route(
            "/api/reports/{id}",
            get(get_report).patch(update_report).delete(delete_report),
        )
        .route("/api/reports/{id}/send-now", post(send_report_now))
}

// ---------------------------------------------------------------------------
// Alerts
// ---------------------------------------------------------------------------

/// `GET /api/alerts?site=…`
async fn list_alerts(State(st): State<AppState>, access: SiteAccess) -> ApiResult<Json<Value>> {
    require_at_least(access.role.as_str(), VIEWER)?;
    let rows = alerts::list_alerts(&st.pg, access.site.id).await?;
    Ok(ok(rows.iter().map(alert_json).collect::<Vec<_>>()))
}

/// An alert, as the settings screen sends it.
#[derive(Debug, Deserialize)]
struct AlertBody {
    /// `spike` | `drop` | `goal` | `error` | `agent_surge` | `citation_gap`.
    kind: String,
    /// Thresholds and window. Missing fields are filled with this kind's
    /// documented defaults rather than left for the worker to invent.
    #[serde(default)]
    config: Option<Value>,
    /// Where a notification goes.
    channels: Value,
}

/// `POST /api/alerts?site=…`
async fn create_alert(
    State(st): State<AppState>,
    auth: AuthUser,
    access: SiteAccess,
    Json(body): Json<AlertBody>,
) -> ApiResult<Json<Value>> {
    require_at_least(access.role.as_str(), MEMBER)?;
    let kind = check_kind(&body.kind)?;
    let config = complete_config(kind, body.config.as_ref())?;
    check_goal_reference(&st, kind, &config, access.site.id).await?;
    let channels = check_channels(&st.cfg, &body.channels, "channels")?;

    let alert =
        alerts::create_alert(&st.pg, new_id(), access.site.id, kind, &config, &channels).await?;
    audit::record(
        &st,
        &auth,
        Entry::new("alert.created")
            .target("alert", alert.id, &alert.kind)
            .site(&access.site)
            .after(alert_audit_view(&alert)),
    )
    .await;
    Ok(ok(alert_json(&alert)))
}

/// An alert as the audit log keeps it. The channels are left out: a webhook
/// address is a credential, and the audit log is read by every admin.
fn alert_audit_view(alert: &alerts::Alert) -> Value {
    json!({ "kind": alert.kind, "config": alert.config })
}

/// A report as the audit log keeps it: its cadence and how many people it
/// goes to, not their addresses or its webhook.
fn report_audit_view(report: &alerts::Report) -> Value {
    json!({
        "cadence": report.cadence,
        "recipients": report.recipients.as_array().map(Vec::len).unwrap_or(0),
    })
}

/// `GET /api/alerts/{id}`
async fn get_alert(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let alert = alerts::get_alert(&st.pg, id).await?;
    reachable(&st, alert.site_id, auth.user.id, VIEWER, "alert").await?;
    Ok(ok(alert_json(&alert)))
}

/// `PATCH /api/alerts/{id}`
async fn update_alert(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<AlertBody>,
) -> ApiResult<Json<Value>> {
    let alert = alerts::get_alert(&st.pg, id).await?;
    let site = reachable(&st, alert.site_id, auth.user.id, MEMBER, "alert").await?;

    let kind = check_kind(&body.kind)?;
    let config = complete_config(kind, body.config.as_ref())?;
    check_goal_reference(&st, kind, &config, alert.site_id).await?;
    let channels = check_channels(&st.cfg, &body.channels, "channels")?;

    let updated = alerts::update_alert(&st.pg, alert.id, kind, &config, &channels).await?;
    audit::record(
        &st,
        &auth,
        Entry::new("alert.updated")
            .target("alert", alert.id, &updated.kind)
            .site(&site)
            .before(alert_audit_view(&alert))
            .after(alert_audit_view(&updated)),
    )
    .await;
    Ok(ok(alert_json(&updated)))
}

/// `DELETE /api/alerts/{id}`
async fn delete_alert(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let alert = alerts::get_alert(&st.pg, id).await?;
    let site = reachable(&st, alert.site_id, auth.user.id, MEMBER, "alert").await?;
    alerts::delete_alert(&st.pg, alert.id).await?;
    audit::record(
        &st,
        &auth,
        Entry::new("alert.deleted")
            .target("alert", alert.id, &alert.kind)
            .site(&site)
            .before(alert_audit_view(&alert)),
    )
    .await;
    Ok(ok(json!({ "deleted": alert.id })))
}

/// `POST /api/alerts/{id}/test` — prove the channels work.
///
/// Sends a message that is *visibly* a test, per `docs/CONTRACT.md` §7.4: every
/// number in a demo is labelled as one. Somebody who finds this in their inbox
/// at 3am must be able to tell in one glance that nothing is wrong.
///
/// Reports per-channel outcomes instead of failing on the first refusal. "The
/// email worked and Slack did not" is the answer the screen needs; a single
/// error would send the operator hunting through all three.
async fn test_alert(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let alert = alerts::get_alert(&st.pg, id).await?;
    let site = reachable(&st, alert.site_id, auth.user.id, MEMBER, "alert").await?;
    let channels = Channels::from_json(&alert.channels);

    let payload = micaforge_mail::AlertPayload {
        kind: alert.kind.clone(),
        headline: format!("Test alert for {} — nothing is wrong", site.name),
        detail: "This message was sent by hand from the alert settings screen to check that this \
             channel is reachable. The figures below are placeholders, not measurements."
            .to_string(),
        metric: "sample metric (not a measurement)".to_string(),
        observed: 0.0,
        expected: 0.0,
        link: format!(
            "{}/app/{}/settings/alerts",
            st.cfg.dashboard_url.trim_end_matches('/'),
            site.site_id_u16()
        ),
    };

    let mut results = Vec::new();
    for address in &channels.emails {
        let outcome = st.mailer.send_alert(address, &site.name, &payload).await;
        results.push(json!({
            "channel": "email",
            "target": address,
            "delivered": outcome.is_ok(),
            "error": outcome.err().map(|e| e.to_string()),
        }));
    }

    if let Some(url) = channels.webhook.as_deref() {
        results.push(
            test_webhook(
                &st,
                url,
                &json!({
                    "test": true,
                    "site": site.domain,
                    "kind": alert.kind,
                    "headline": payload.headline,
                }),
            )
            .await,
        );
    }
    if let Some(url) = channels.slack.as_deref() {
        let mut result = test_webhook(&st, url, &json!({ "text": payload.headline })).await;
        result["channel"] = json!("slack");
        results.push(result);
    }
    if let Some(url) = channels.discord.as_deref() {
        let mut result = test_webhook(
            &st,
            url,
            &json!({ "content": payload.headline, "allowed_mentions": { "parse": [] } }),
        )
        .await;
        result["channel"] = json!("discord");
        results.push(result);
    }
    if let Some(target) = channels.telegram.as_ref() {
        let sent = match target.token(&st.cfg) {
            Ok(token) => micaforge_jobs::chat::telegram_send(
                &st.http,
                &token,
                &target.chat_id,
                &payload.headline,
                None,
            )
            .await
            .map(|_| ()),
            Err(e) => Err(e),
        };
        if let Err(e) = &sent {
            tracing::warn!(error = %e, "test telegram message failed");
        }
        results.push(json!({
            "channel": "telegram",
            "target": target.chat_id,
            "delivered": sent.is_ok(),
            "error": sent.err().map(|_| "the message was not accepted; check the bot token and that the bot is in the chat"),
        }));
    }

    Ok(ok(json!({
        "alert_id": alert.id,
        "is_test": true,
        "mail_delivered": st.mailer.is_sending(),
        "results": results,
    })))
}

/// POST a body to a webhook and describe what happened.
///
/// The description is categorical on purpose; see the module documentation.
/// The full detail, host included and path left out, goes to the log for the
/// operator.
async fn test_webhook(st: &AppState, url: &str, body: &Value) -> Value {
    match outbound::post_json(&st.http, url, body, TEST_WEBHOOK_TIMEOUT).await {
        Ok(status) => json!({
            "channel": "webhook",
            "target": url,
            "delivered": true,
            "status": status,
        }),
        Err(failure) => {
            tracing::warn!(error = %failure, "test webhook failed");
            let mut result = json!({
                "channel": "webhook",
                "target": url,
                "delivered": false,
                "error": failure.public_message(),
            });
            if let FailureKind::Status(status) = failure.kind {
                result["status"] = json!(status);
            }
            result
        }
    }
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

/// `GET /api/reports?site=…`
async fn list_reports(State(st): State<AppState>, access: SiteAccess) -> ApiResult<Json<Value>> {
    require_at_least(access.role.as_str(), VIEWER)?;
    let rows = alerts::list_reports(&st.pg, access.site.id).await?;
    Ok(ok(rows.iter().map(report_json).collect::<Vec<_>>()))
}

/// A scheduled digest, as the settings screen sends it.
#[derive(Debug, Deserialize)]
struct ReportBody {
    /// `daily` | `weekly` | `monthly`.
    cadence: String,
    /// Who receives it.
    recipients: Value,
    /// How it is delivered. Merged with `recipients` at send time.
    #[serde(default)]
    channels: Option<Value>,
}

/// `POST /api/reports?site=…`
///
/// The first run is computed here, in the **site's** timezone, not the reader's:
/// a weekly report for a site in Lisbon should arrive on Monday morning in
/// Lisbon whoever configured it.
async fn create_report(
    State(st): State<AppState>,
    auth: AuthUser,
    access: SiteAccess,
    Json(body): Json<ReportBody>,
) -> ApiResult<Json<Value>> {
    require_at_least(access.role.as_str(), MEMBER)?;
    let cadence = check_cadence(&body.cadence)?;
    let recipients = check_channels(&st.cfg, &body.recipients, "recipients")?;
    let channels = match body.channels.as_ref() {
        Some(value) => check_channels(&st.cfg, value, "channels")?,
        None => json!({}),
    };
    let next_run = next_run(&access.site.timezone, cadence);

    let report = alerts::create_report(
        &st.pg,
        new_id(),
        access.site.id,
        cadence,
        &recipients,
        &channels,
        next_run,
    )
    .await?;
    audit::record(
        &st,
        &auth,
        Entry::new("report.created")
            .target("report", report.id, &report.cadence)
            .site(&access.site)
            .after(report_audit_view(&report)),
    )
    .await;
    Ok(ok(report_json(&report)))
}

/// `GET /api/reports/{id}`
async fn get_report(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let report = alerts::get_report(&st.pg, id).await?;
    reachable(&st, report.site_id, auth.user.id, VIEWER, "report").await?;
    Ok(ok(report_json(&report)))
}

/// `PATCH /api/reports/{id}`
///
/// Changing the cadence re-computes the next run. Leaving it where it was would
/// send tomorrow's daily digest to somebody who just asked for a monthly one.
async fn update_report(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ReportBody>,
) -> ApiResult<Json<Value>> {
    let report = alerts::get_report(&st.pg, id).await?;
    let site = reachable(&st, report.site_id, auth.user.id, MEMBER, "report").await?;

    let cadence = check_cadence(&body.cadence)?;
    let recipients = check_channels(&st.cfg, &body.recipients, "recipients")?;
    let channels = match body.channels.as_ref() {
        Some(value) => check_channels(&st.cfg, value, "channels")?,
        None => report.channels.clone(),
    };

    let updated = alerts::update_report(&st.pg, report.id, cadence, &recipients, &channels).await?;
    audit::record(
        &st,
        &auth,
        Entry::new("report.updated")
            .target("report", report.id, &updated.cadence)
            .site(&site)
            .before(report_audit_view(&report))
            .after(report_audit_view(&updated)),
    )
    .await;

    if cadence != report.cadence {
        if let Some(next) = next_run(&site.timezone, cadence) {
            alerts::set_next_run(&st.pg, report.id, next).await?;
            return Ok(ok(report_json(
                &alerts::get_report(&st.pg, report.id).await?,
            )));
        }
    }
    Ok(ok(report_json(&updated)))
}

/// `DELETE /api/reports/{id}`
async fn delete_report(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let report = alerts::get_report(&st.pg, id).await?;
    let site = reachable(&st, report.site_id, auth.user.id, MEMBER, "report").await?;
    alerts::delete_report(&st.pg, report.id).await?;
    audit::record(
        &st,
        &auth,
        Entry::new("report.deleted")
            .target("report", report.id, &report.cadence)
            .site(&site)
            .before(report_audit_view(&report)),
    )
    .await;
    Ok(ok(json!({ "deleted": report.id })))
}

/// `POST /api/reports/{id}/send-now` — build and send it immediately.
///
/// Queued rather than run inline. Building a report reads a month of ClickHouse
/// and then talks to an SMTP relay, neither of which belongs inside a request a
/// browser is waiting on.
///
/// The schedule is untouched: an operator asking for a copy now must not thereby
/// skip tomorrow's.
async fn send_report_now(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let report = alerts::get_report(&st.pg, id).await?;
    reachable(&st, report.site_id, auth.user.id, MEMBER, "report").await?;

    let job = micaforge_jobs::enqueue_now(
        &st.pg,
        micaforge_jobs::Kind::SendReport,
        &micaforge_jobs::send_report::Payload {
            report: Some(report.id),
        },
    )
    .await?;

    Ok(ok(json!({
        "queued": true,
        "job_id": job,
        "report_id": report.id,
        "next_run_at": report.next_run_at,
    })))
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Validate an alert kind.
fn check_kind(raw: &str) -> Result<&'static str> {
    let kind = raw.trim();
    ALERT_KINDS
        .iter()
        .copied()
        .find(|k| *k == kind)
        .ok_or_else(|| {
            Error::validation("kind", format!("must be one of {}", ALERT_KINDS.join(", ")))
        })
}

/// Validate a cadence.
fn check_cadence(raw: &str) -> Result<&'static str> {
    let cadence = raw.trim();
    CADENCES
        .iter()
        .copied()
        .find(|c| *c == cadence)
        .ok_or_else(|| {
            Error::validation("cadence", format!("must be one of {}", CADENCES.join(", ")))
        })
}

/// The keys the `check_alerts` worker reads from `alerts.config`
/// ([`AlertConfig`]). `k` is its alias for `sigma`.
const CONFIG_KEYS: &[&str] = &[
    "enabled",
    "sigma",
    "k",
    "window_minutes",
    "weeks",
    "cooldown_minutes",
    "min_events",
    "metric",
    "agent",
    "factor",
    "threshold",
    "goal",
    "below",
    "above",
    "pathname",
];

/// Fill an alert config out to everything its kind needs, in the names the
/// `check_alerts` worker reads.
///
/// Every default here is a documented product decision rather than a fallback:
/// the worker reads these fields directly, so what is stored is what fires. A
/// key the worker does not read is refused, because it would be stored and
/// never take effect.
fn complete_config(kind: &str, supplied: Option<&Value>) -> Result<Value> {
    let mut config = match supplied {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::Null) | None => Map::new(),
        Some(_) => return Err(Error::validation("config", "must be a JSON object")),
    };

    if let Some(unknown) = config.keys().find(|k| !CONFIG_KEYS.contains(&k.as_str())) {
        return Err(Error::validation(
            format!("config.{unknown}"),
            format!("is not an alert setting; use {}", CONFIG_KEYS.join(", ")),
        ));
    }

    match kind {
        // Three standard deviations past the same hour of the last four weeks.
        "spike" | "drop" => {
            default_str(&mut config, "metric", "visitors");
            match config.get("metric").and_then(Value::as_str) {
                Some("visitors" | "pageviews") => {}
                _ => {
                    return Err(Error::validation(
                        "config.metric",
                        "must be visitors or pageviews",
                    ))
                }
            }
        }
        // Fewer than one conversion in a day, unless the operator says otherwise.
        "goal" => {
            if !config.contains_key("goal") {
                return Err(Error::validation(
                    "config.goal",
                    "a goal alert has to name the goal it watches",
                ));
            }
            if !config.contains_key("below") && !config.contains_key("above") {
                default_number(&mut config, "below", 1.0);
            }
            default_number(&mut config, "window_minutes", 24.0 * 60.0);
        }
        // More than ten errors in the hour.
        "error" => default_number(&mut config, "threshold", 10.0),
        // Three times the agent's own rate for this hour of the week. Crawl
        // volume is spiky by nature, so the bar is higher than for people.
        "agent_surge" => {
            let slug = config.get("agent").and_then(Value::as_str).unwrap_or("");
            if slug.is_empty() {
                return Err(Error::validation(
                    "config.agent",
                    "an agent surge alert has to name the agent it watches",
                ));
            }
            if micaforge_agents::catalog::find_by_slug(slug).is_none() {
                return Err(Error::validation(
                    "config.agent",
                    format!("`{slug}` is not a known agent; see /api/agents/catalog"),
                ));
            }
            default_number(&mut config, "factor", 3.0);
        }
        // Fifty fetches per answer-engine arrival, over the worker's week.
        "citation_gap" => default_number(&mut config, "threshold", 50.0),
        _ => {}
    }

    let cooldown = config
        .get("cooldown_minutes")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_COOLDOWN_MINUTES);
    if !(MIN_COOLDOWN_MINUTES..=MAX_COOLDOWN_MINUTES).contains(&cooldown) {
        return Err(Error::validation(
            "config.cooldown_minutes",
            format!("must be between {MIN_COOLDOWN_MINUTES} and {MAX_COOLDOWN_MINUTES}"),
        ));
    }
    config.insert("cooldown_minutes".to_string(), json!(cooldown));

    // Every threshold in every kind is a positive quantity, so one check covers
    // them all and a negative value cannot reach the worker.
    for field in ["sigma", "k", "factor", "threshold", "below", "above"] {
        if let Some(value) = config.get(field) {
            let Some(number) = value.as_f64() else {
                return Err(Error::validation(
                    format!("config.{field}"),
                    "must be a number",
                ));
            };
            if !(number.is_finite() && number > 0.0) {
                return Err(Error::validation(
                    format!("config.{field}"),
                    "must be greater than zero",
                ));
            }
        }
    }
    whole_in(&mut config, "window_minutes", 5, 24 * 60)?;
    whole_in(&mut config, "weeks", 2, 52)?;
    whole_in(&mut config, "min_events", 0, i64::from(u32::MAX))?;

    let config = Value::Object(config);
    serde_json::from_value::<AlertConfig>(config.clone())
        .map_err(|e| Error::validation("config", format!("is not usable: {e}")))?;
    Ok(config)
}

/// Check that an optional whole-number setting lies in `min..=max`, and store
/// it as an integer so the worker's unsigned fields can read it.
fn whole_in(config: &mut Map<String, Value>, key: &str, min: i64, max: i64) -> Result<()> {
    let Some(value) = config.get(key) else {
        return Ok(());
    };
    let whole = value
        .as_f64()
        .filter(|n| n.fract() == 0.0 && (min as f64..=max as f64).contains(n));
    let Some(n) = whole else {
        return Err(Error::validation(
            format!("config.{key}"),
            format!("must be a whole number from {min} to {max}"),
        ));
    };
    config.insert(key.to_string(), json!(n as i64));
    Ok(())
}

/// Insert a string default when the key is absent.
fn default_str(config: &mut Map<String, Value>, key: &str, value: &str) {
    config
        .entry(key.to_string())
        .or_insert_with(|| json!(value));
}

/// Insert a numeric default when the key is absent.
fn default_number(config: &mut Map<String, Value>, key: &str, value: f64) {
    config
        .entry(key.to_string())
        .or_insert_with(|| json!(value));
}

/// Refuse a goal alert pointed at another site's goal.
async fn check_goal_reference(
    st: &AppState,
    kind: &str,
    config: &Value,
    site_id: Uuid,
) -> Result<()> {
    if kind != "goal" {
        return Ok(());
    }
    let raw = config
        .get("goal")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::validation("config.goal", "must be a goal id"))?;
    let goal_id = raw
        .parse::<Uuid>()
        .map_err(|_| Error::validation("config.goal", "is not a goal id"))?;

    let goal = goals::get(&st.pg, goal_id).await?;
    if goal.site_id != site_id {
        return Err(Error::validation("config.goal", "belongs to another site"));
    }
    Ok(())
}

/// Validate a channels or recipients document against the worker's own parser.
///
/// Read with [`Channels::from_json`], then checked: every address has to be an
/// address, and every webhook has to be a URL that does not point at the local
/// network. A document that parses to nothing at all is refused, because a
/// notification with nowhere to go is a notification that will not arrive.
pub(crate) fn check_channels(cfg: &Config, value: &Value, field: &str) -> Result<Value> {
    let value = &seal_telegram(cfg, value, field)?;
    let parsed = Channels::from_json(value);
    if parsed.is_empty() {
        return Err(Error::validation(
            field,
            "needs at least one address or webhook; nothing here would be delivered",
        ));
    }
    if parsed.emails.len() > MAX_RECIPIENTS {
        return Err(Error::validation(
            field,
            format!("cannot name more than {MAX_RECIPIENTS} addresses"),
        ));
    }

    for address in &parsed.emails {
        clean_email(address).map_err(|_| {
            Error::validation(field, format!("`{address}` is not a valid email address"))
        })?;
    }
    for url in [
        parsed.webhook.as_deref(),
        parsed.slack.as_deref(),
        parsed.discord.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        micaforge_jobs::fetch::guard_url(url)
            .map_err(|e| Error::validation(field, e.to_string()))?;
    }
    if let Some(target) = parsed.telegram.as_ref() {
        // The sealed token must open, here, for this chat: a document that
        // carries someone else's sealed blob is refused now rather than
        // failing silently at 3am.
        target.token(cfg).map_err(|_| {
            Error::validation(
                field,
                "the Telegram bot token is missing or unreadable; enter it again",
            )
        })?;
    }

    Ok(value.clone())
}

/// Replace a Telegram `bot_token` with its sealed form, keeping everything else.
fn seal_telegram(cfg: &Config, value: &Value, field: &str) -> Result<Value> {
    let mut doc = value.clone();
    let Some(telegram) = doc.get_mut("telegram").and_then(Value::as_object_mut) else {
        return Ok(doc);
    };
    let chat_id = match telegram.get("chat_id") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => {
            return Err(Error::validation(
                field,
                "a Telegram channel needs a chat_id",
            ))
        }
    };
    if chat_id.is_empty() || chat_id.len() > 64 {
        return Err(Error::validation(
            field,
            "a Telegram channel needs a chat_id",
        ));
    }
    telegram.insert("chat_id".to_string(), json!(chat_id));
    if let Some(token) = telegram
        .remove("bot_token")
        .and_then(|v| v.as_str().map(str::trim).map(str::to_string))
        .filter(|t| !t.is_empty())
    {
        let sealed = channels_doc::seal_telegram_token(cfg, &chat_id, &token)?;
        telegram.insert("bot_token_sealed".to_string(), json!(sealed));
    }
    Ok(doc)
}

/// When a report of this cadence should next go out, in the site's own zone.
fn next_run(timezone: &str, cadence: &str) -> Option<chrono::DateTime<Utc>> {
    let tz: chrono_tz::Tz = timezone.parse().unwrap_or(chrono_tz::UTC);
    micaforge_jobs::schedule::next_report_run(Utc::now(), cadence, tz)
}

// ---------------------------------------------------------------------------
// Shaping and shared authorisation
// ---------------------------------------------------------------------------

/// One alert on the wire.
fn alert_json(alert: &alerts::Alert) -> Value {
    let channels = Channels::from_json(&alert.channels);
    json!({
        "id": alert.id,
        "site_id": alert.site_id,
        "kind": alert.kind,
        "config": alert.config,
        "channels": alert.channels,
        "last_fired_at": alert.last_fired_at,
        // Resolved so the screen can say "3 addresses, 1 webhook" without
        // re-implementing the lenient parser the worker uses.
        "resolved_channels": resolved(&channels),
    })
}

/// What a channels document resolves to, for the screen. Never a token.
fn resolved(channels: &Channels) -> Value {
    json!({
        "emails": channels.emails,
        "webhook": channels.webhook,
        "slack": channels.slack,
        "discord": channels.discord,
        "telegram": channels.telegram.as_ref().map(|t| json!({ "chat_id": t.chat_id })),
    })
}

/// One report on the wire.
fn report_json(report: &alerts::Report) -> Value {
    let channels =
        Channels::from_json(&report.recipients).merge(Channels::from_json(&report.channels));
    json!({
        "id": report.id,
        "site_id": report.site_id,
        "cadence": report.cadence,
        "recipients": report.recipients,
        "channels": report.channels,
        "next_run_at": report.next_run_at,
        "resolved_channels": resolved(&channels),
    })
}

/// Assert the caller may act on an object belonging to `site_id`, and hand back
/// the site, which the alert test and the report schedule both need.
async fn reachable(
    st: &AppState,
    site_id: Uuid,
    user_id: Uuid,
    needed: &str,
    what: &str,
) -> Result<micaforge_store::models::sites::Site> {
    match authorize_site(&st.pg, site_id, user_id, needed).await {
        Ok(site) => Ok(site),
        Err(Error::NotFound(_)) => Err(Error::not_found(what.to_string())),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn every_contract_kind_is_accepted_and_nothing_else() {
        for kind in ALERT_KINDS {
            assert!(check_kind(kind).is_ok());
        }
        assert!(
            check_kind("agent_surge").is_ok(),
            "the wedge has its own alert"
        );
        assert!(check_kind("citation_gap").is_ok());
        assert!(check_kind("vibes").is_err());
    }

    #[test]
    fn a_config_leaves_the_endpoint_complete() {
        let config = complete_config("spike", None).unwrap();
        assert_eq!(config["metric"], json!("visitors"));
        assert_eq!(config["cooldown_minutes"], json!(DEFAULT_COOLDOWN_MINUTES));
    }

    #[test]
    fn a_supplied_value_is_never_overwritten_by_a_default() {
        let config =
            complete_config("drop", Some(&json!({ "sigma": 2, "metric": "pageviews" }))).unwrap();
        assert_eq!(config["sigma"], json!(2));
        assert_eq!(config["metric"], json!("pageviews"));
    }

    #[test]
    fn a_key_the_worker_does_not_read_is_refused() {
        assert_eq!(
            complete_config("spike", Some(&json!({ "multiple": 3 })))
                .unwrap_err()
                .field(),
            Some("config.multiple")
        );
        assert!(complete_config("drop", Some(&json!({ "metric": "sessions" }))).is_err());
    }

    #[test]
    fn a_goal_alert_must_name_its_goal() {
        assert_eq!(
            complete_config("goal", None).unwrap_err().field(),
            Some("config.goal")
        );
        let config = complete_config(
            "goal",
            Some(&json!({ "goal": "018f8f00-0000-7000-8000-000000000000" })),
        )
        .unwrap();
        assert_eq!(config["below"], json!(1.0));
        assert_eq!(config["window_minutes"], json!(1440));
    }

    #[test]
    fn an_agent_surge_alert_must_name_a_known_agent() {
        assert_eq!(
            complete_config("agent_surge", None).unwrap_err().field(),
            Some("config.agent")
        );
        assert!(
            complete_config("agent_surge", Some(&json!({ "agent": "no-such-agent" }))).is_err()
        );
        let slug = micaforge_agents::catalog::CATALOG[0].slug;
        let config = complete_config("agent_surge", Some(&json!({ "agent": slug }))).unwrap();
        assert_eq!(config["factor"], json!(3.0));
    }

    #[test]
    fn thresholds_have_to_be_positive_numbers() {
        assert_eq!(
            complete_config("spike", Some(&json!({ "sigma": -5 })))
                .unwrap_err()
                .field(),
            Some("config.sigma")
        );
        assert_eq!(
            complete_config("error", Some(&json!({ "threshold": 0 })))
                .unwrap_err()
                .field(),
            Some("config.threshold")
        );
        assert!(complete_config("spike", Some(&json!({ "window_minutes": "soon" }))).is_err());
        assert!(complete_config("spike", Some(&json!({ "window_minutes": 2 }))).is_err());
        assert!(complete_config("spike", Some(&json!(["not", "an", "object"]))).is_err());
    }

    #[test]
    fn the_cooldown_is_bounded_so_an_alert_cannot_become_a_pager() {
        assert!(complete_config("error", Some(&json!({ "cooldown_minutes": 1 }))).is_err());
        assert!(complete_config("error", Some(&json!({ "cooldown_minutes": 100_000 }))).is_err());
        let ok = complete_config("error", Some(&json!({ "cooldown_minutes": 15 }))).unwrap();
        assert_eq!(ok["cooldown_minutes"], json!(15));
    }

    #[test]
    fn the_citation_gap_alert_has_a_ratio() {
        let config = complete_config("citation_gap", None).unwrap();
        assert_eq!(config["threshold"], json!(50.0));
    }

    #[test]
    fn channels_are_refused_when_nothing_would_be_delivered() {
        assert!(check_channels(&test_cfg(), &json!({}), "channels").is_err());
        assert!(check_channels(&test_cfg(), &json!([]), "channels").is_err());
        // A key the parser does not know contributes nothing, so it is refused
        // rather than silently stored as a channel that never fires.
        assert!(
            check_channels(&test_cfg(), &json!({ "sms": "+351000000000" }), "channels").is_err()
        );
    }

    #[test]
    fn channels_accept_every_shape_the_worker_reads() {
        assert!(check_channels(&test_cfg(), &json!(["ops@example.com"]), "channels").is_ok());
        assert!(check_channels(
            &test_cfg(),
            &json!({ "email": "ops@example.com" }),
            "channels"
        )
        .is_ok());
        assert!(check_channels(
            &test_cfg(),
            &json!({ "emails": ["a@example.com", "b@example.com"] }),
            "channels"
        )
        .is_ok());
    }

    #[test]
    fn a_bad_address_is_named_rather_than_dropped() {
        let err =
            check_channels(&test_cfg(), &json!(["not-an-address"]), "recipients").unwrap_err();
        assert_eq!(err.field(), Some("recipients"));
    }

    #[test]
    fn a_webhook_cannot_point_at_the_local_network() {
        // Otherwise "send my alerts here" is a request-forgery primitive.
        assert!(check_channels(
            &test_cfg(),
            &json!({ "webhook": "http://127.0.0.1/admin" }),
            "channels"
        )
        .is_err());
        assert!(check_channels(
            &test_cfg(),
            &json!({ "webhook": "file:///etc/passwd" }),
            "channels"
        )
        .is_err());
        assert!(check_channels(
            &test_cfg(),
            &json!({ "webhook": "https://hooks.example.com/abc" }),
            "channels"
        )
        .is_ok());
    }

    pub(crate) fn test_cfg() -> Config {
        Config {
            bind_addr: "127.0.0.1:0".into(),
            database_url: "postgres://localhost/micaforge".into(),
            clickhouse_url: "http://localhost:8123".into(),
            clickhouse_db: "micaforge".into(),
            clickhouse_user: "default".into(),
            clickhouse_password: String::new(),
            redis_url: "redis://127.0.0.1:6379".into(),
            public_url: "https://mf.example.com".into(),
            dashboard_url: "https://app.example.com".into(),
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
            chat: Default::default(),
            feedback_channel: Default::default(),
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

    #[test]
    fn a_telegram_token_is_sealed_before_it_is_stored() {
        let cfg = test_cfg();
        let stored = check_channels(
            &cfg,
            &json!({ "telegram": { "chat_id": -100123, "bot_token": "123:secret-token" } }),
            "channels",
        )
        .unwrap();
        let text = stored.to_string();
        assert!(
            !text.contains("secret-token"),
            "the plaintext never reaches Postgres"
        );
        assert_eq!(stored["telegram"]["chat_id"], "-100123");
        assert!(stored["telegram"]["bot_token_sealed"].is_string());

        // Sent back unchanged, it is kept and still opens.
        let again = check_channels(&cfg, &stored, "channels").unwrap();
        assert_eq!(
            again["telegram"]["bot_token_sealed"],
            stored["telegram"]["bot_token_sealed"]
        );

        // Moved to another chat, it no longer opens, and the write is refused.
        let mut moved = stored.clone();
        moved["telegram"]["chat_id"] = json!("-200");
        assert!(check_channels(&cfg, &moved, "channels").is_err());

        // Without a token at all there is nothing to send with.
        assert!(check_channels(
            &cfg,
            &json!({ "telegram": { "chat_id": "-100" } }),
            "channels"
        )
        .is_err());
        assert!(check_channels(
            &cfg,
            &json!({ "telegram": { "bot_token": "1:a" } }),
            "channels"
        )
        .is_err());
    }

    #[test]
    fn a_discord_webhook_is_a_channel_and_is_guarded() {
        assert!(check_channels(
            &test_cfg(),
            &json!({ "discord": "https://discord.com/api/webhooks/1/abc" }),
            "channels"
        )
        .is_ok());
        assert!(check_channels(
            &test_cfg(),
            &json!({ "discord": "http://10.0.0.5/hook" }),
            "channels"
        )
        .is_err());
    }

    #[test]
    fn cadences_are_the_three_the_contract_names() {
        for cadence in CADENCES {
            assert!(check_cadence(cadence).is_ok());
        }
        assert!(check_cadence("hourly").is_err());
    }

    #[test]
    fn the_next_run_lands_in_the_future_in_the_sites_own_zone() {
        for cadence in CADENCES {
            let at = next_run("Europe/Lisbon", cadence).expect("a cadence must schedule");
            assert!(at > Utc::now(), "{cadence} scheduled in the past");
        }
        // A zone that will not parse falls back to UTC rather than failing.
        assert!(next_run("Mars/Olympus", "daily").is_some());
    }
}
