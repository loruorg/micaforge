//! `/api/mail/*`: help email, and the way out of it.
//!
//! The unsubscribe link works without a session, because it is read in a mail
//! client. Its token is an HMAC of the account id
//! ([`micaforge_core::Config::unsubscribe_token`]), so it opens nothing else.
//!
//! A `GET` only shows a button: mail scanners open every link in a message, and
//! must not unsubscribe anybody. The `POST` does it, from that button and from
//! the one-click button of a mail client (RFC 8058).

use axum::extract::{Query, State};
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use micaforge_core::{crypto, Error, Result};
use micaforge_store::models::help_mail;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::AuthUser;
use crate::response::ok;
use crate::state::AppState;

type ApiResult<T> = std::result::Result<T, ApiError>;

/// The unsubscribe link and the account setting.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/mail/unsubscribe", get(confirm_page).post(unsubscribe))
        .route("/api/mail/preferences", get(read).patch(write))
}

/// Who, and the proof that the link came from an email to them.
#[derive(Debug, Deserialize)]
struct Link {
    user: Uuid,
    token: String,
}

fn check(st: &AppState, link: &Link) -> Result<()> {
    if crypto::digests_match(&st.cfg.unsubscribe_token(link.user), &link.token) {
        Ok(())
    } else {
        Err(Error::BadRequest(
            "this unsubscribe link is not complete; copy the whole address from the email".into(),
        ))
    }
}

/// `GET /api/mail/unsubscribe` — a page with one button.
async fn confirm_page(State(st): State<AppState>, Query(link): Query<Link>) -> ApiResult<Response> {
    check(&st, &link)?;
    Ok(page(
        "Stop help emails?",
        "You still get sign-in codes, receipts, invitations, reports and alerts.",
        "<form method=\"post\"><button>Unsubscribe</button></form>",
    ))
}

/// `POST /api/mail/unsubscribe` — done, for a person and for a mail client.
async fn unsubscribe(State(st): State<AppState>, Query(link): Query<Link>) -> ApiResult<Response> {
    check(&st, &link)?;
    help_mail::set_wanted(&st.pg, link.user, false).await?;
    Ok(page(
        "You are unsubscribed",
        "Micaforge sends you no more help emails. You can turn them on again in your account settings.",
        "",
    ))
}

/// A page of fixed text. Nothing from the request is printed in it.
fn page(heading: &'static str, sentence: &'static str, form: &'static str) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex\"><title>{heading}</title><style>\
         body{{margin:0;background:#f3f3f5;color:#18181b;font:1rem/1.6 ui-sans-serif,system-ui,sans-serif}}\
         main{{max-width:26rem;margin:15vh auto 0;padding:1.5rem;background:#fff;border-radius:10px}}\
         h1{{margin:0 0 .5rem;font-size:1.375rem;line-height:1.25;color:#09090b}}p{{margin:0;color:#52525b}}\
         button{{margin-top:1.25rem;height:44px;padding:0 1.25rem;border:0;border-radius:6px;\
         background:#09090b;color:#fff;font:inherit;cursor:pointer}}</style></head>\
         <body><main><h1>{heading}</h1><p>{sentence}</p>{form}</main></body></html>"
    );
    let mut response = html.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `GET /api/mail/preferences` — the setting of the signed-in account. `null`
/// on an install that sends no help email.
async fn read(State(st): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require_session()?;
    let help = if st.cfg.billing_enabled {
        Some(help_mail::wanted(&st.pg, auth.user.id).await?)
    } else {
        None
    };
    Ok(ok(json!({ "help": help })))
}

/// The setting to store.
#[derive(Debug, Deserialize)]
struct Preferences {
    help: bool,
}

/// `PATCH /api/mail/preferences`.
async fn write(
    State(st): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Preferences>,
) -> ApiResult<Json<Value>> {
    auth.require_session()?;
    help_mail::set_wanted(&st.pg, auth.user.id, body.help).await?;
    Ok(ok(json!({ "help": body.help })))
}
