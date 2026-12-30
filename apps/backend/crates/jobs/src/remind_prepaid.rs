//! `remind_prepaid` — tell the owner that the time paid for in advance ends soon.
//!
//! A crypto payment does not renew, so without this email a plan would end with
//! no notice. It goes out once, [`prepaid::ENDING`] before the end, and only
//! while billing is on.

use chrono::Utc;
use micaforge_core::Result;
use micaforge_mail::templates::Prepaid;
use micaforge_store::models::prepaid::{self, Ending};
use micaforge_store::models::{orgs, users};
use serde::{Deserialize, Serialize};

use crate::JobCtx;

/// Nothing to configure.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Payload {}

/// Send the emails that are due.
pub async fn run(ctx: &JobCtx, _payload: Payload) -> Result<()> {
    if !ctx.cfg.billing_enabled {
        return Ok(());
    }
    for ending in prepaid::claim_ending(&ctx.pg, Utc::now()).await? {
        if let Err(e) = send(ctx, &ending).await {
            tracing::warn!(org = %ending.org_id, error = %e, "a prepaid reminder could not be sent");
            prepaid::release_ending(&ctx.pg, ending.id).await?;
        }
    }
    Ok(())
}

async fn send(ctx: &JobCtx, ending: &Ending) -> Result<()> {
    let org = orgs::get(&ctx.pg, ending.org_id).await?;
    let owner = users::get(&ctx.pg, org.owner_id).await?;
    let notice = Prepaid {
        org: org.name,
        plan: ctx
            .cfg
            .plan(&ending.plan_id)
            .map_or_else(|| ending.plan_id.clone(), |p| p.name.clone()),
        until: ending.period_end,
        link: format!("{}/app/settings/billing", ctx.cfg.dashboard_url),
    };
    ctx.mailer.send_prepaid_ending(&owner.email, &notice).await
}
