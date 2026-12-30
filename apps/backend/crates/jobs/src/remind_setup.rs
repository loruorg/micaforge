//! `remind_setup` — help a new account whose sites sent nothing.
//!
//! An account without data shows nothing, so its owner gets one email that says
//! where the script tag is. Once per person, from three days after the sign-up,
//! only while billing is on (the hosted service), and never to somebody who
//! refused it. It stops by itself: an account with any data is not asked again.

use chrono::Utc;
use micaforge_core::{Error, Result};
use micaforge_mail::templates::SetupHelp;
use micaforge_store::ch::Ch;
use micaforge_store::models::help_mail::{self, Candidate};
use serde::{Deserialize, Serialize};

use crate::JobCtx;

/// Nothing to configure.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Payload {}

/// Send the emails that are due.
pub async fn run(ctx: &JobCtx, _payload: Payload) -> Result<()> {
    if !ctx.cfg.billing_enabled || !ctx.mailer.is_sending() {
        return Ok(());
    }
    for account in help_mail::candidates(&ctx.pg, Utc::now()).await? {
        if has_data(&ctx.ch, &account).await? {
            continue;
        }
        if !help_mail::claim_setup(&ctx.pg, account.user_id).await? {
            continue;
        }
        if let Err(e) = ctx
            .mailer
            .send_setup_help(&account.email, &help(ctx, &account))
            .await
        {
            tracing::warn!(user = %account.user_id, error = %e, "a help email could not be sent");
            help_mail::release_setup(&ctx.pg, account.user_id).await?;
        }
    }
    Ok(())
}

fn help(ctx: &JobCtx, account: &Candidate) -> SetupHelp {
    let app = format!("{}/app", ctx.cfg.dashboard_url);
    SetupHelp {
        domain: account.domain.clone(),
        link: account.newest_site.map_or_else(
            || format!("{app}/new"),
            |id| format!("{app}/{id}/onboarding"),
        ),
        unsubscribe: ctx.cfg.unsubscribe_url(account.user_id),
    }
}

/// True when any site of the account has a row from a person or a crawler.
async fn has_data(ch: &Ch, account: &Candidate) -> Result<bool> {
    if account.site_ids.is_empty() {
        return Ok(false);
    }
    let ids: Vec<u16> = account
        .site_ids
        .iter()
        .filter_map(|id| u16::try_from(*id).ok())
        .collect();
    let rows = ch
        .client()
        .query(
            "SELECT count() FROM (
                 SELECT 1 FROM events WHERE has(?, site_id) LIMIT 1
                 UNION ALL
                 SELECT 1 FROM agent_events WHERE has(?, site_id) LIMIT 1)",
        )
        .bind(&ids)
        .bind(&ids)
        .fetch_one::<u64>()
        .await
        .map_err(|e| Error::Database(format!("clickhouse setup check: {e}")))?;
    Ok(rows > 0)
}
