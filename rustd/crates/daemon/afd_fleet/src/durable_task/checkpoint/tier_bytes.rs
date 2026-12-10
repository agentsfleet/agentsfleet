//! Independent required versus build-cache byte ceilings for object registration.

use super::row::Plan;
use crate::{
    Result,
    durable_task::{DurableTaskRefusal, DurableTasks, storage::registration::NewObject},
    error::query,
    run::save_ceilings::{self, Oversize},
};
use af_wire::durable_task::{CHECKPOINT_BUILD_CACHE_KIND, CheckpointMode};
use afd_api_wire::activity::SaveScope;
use sqlx::PgConnection;

#[derive(sqlx::FromRow)]
struct TierUploaded {
    required_accounted_bytes: i64,
    cache_plaintext_bytes: i64,
}

/// Outcome of checking required and build-cache byte ceilings for a batch.
pub(super) enum Budget {
    Fits(i64),
    RequiredOversize(Oversize),
    CacheLimitExhausted,
}

/// Checks required and build-cache byte ceilings independently for `new`.
///
/// Required objects (`kind != "build_cache"`) are bounded by `save_ceilings`
/// (returning `Budget::RequiredOversize` so the fleet receives the standard
/// refusal notice). Build-cache objects (`kind == "build_cache"`) are bounded
/// by `build_cache.effective_max_bytes()` independently of the required
/// ceiling.
pub(super) async fn check(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    plan: &Plan,
    scope: SaveScope,
    new: &[NewObject],
) -> Result<Budget> {
    let required_ceiling = tasks.runs.limits().save_ceilings.of(scope);
    let cache_ceiling = tasks.times().build_cache.effective_max_bytes();
    let mut required_new = 0_i64;
    let mut cache_new_accounted = 0_i64;
    let mut cache_new_plaintext = 0_i64;
    for object in new {
        if object.kind == CHECKPOINT_BUILD_CACHE_KIND {
            cache_new_accounted = cache_new_accounted
                .checked_add(object.accounted_bytes)
                .unwrap_or(i64::MAX);
            cache_new_plaintext = cache_new_plaintext
                .checked_add(object.plaintext_size)
                .unwrap_or(i64::MAX);
        } else {
            required_new = required_new
                .checked_add(object.accounted_bytes)
                .unwrap_or(i64::MAX);
        }
    }
    let total_new = required_new
        .checked_add(cache_new_accounted)
        .unwrap_or(i64::MAX);
    // Fast path: no build-cache bytes in this batch and total already fits required ceiling.
    if cache_new_plaintext == 0
        && save_ceilings::past(plan.uploaded_bytes, required_new, required_ceiling).is_none()
    {
        return Ok(Budget::Fits(total_new));
    }
    if cache_new_plaintext > 0 && plan.mode()? == CheckpointMode::RetainBase {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let prior = prior_bytes(connection, plan).await?;
    if let Some(oversize) = save_ceilings::past(
        prior.required_accounted_bytes,
        required_new,
        required_ceiling,
    ) {
        return Ok(Budget::RequiredOversize(oversize));
    }
    if save_ceilings::past(
        prior.cache_plaintext_bytes,
        cache_new_plaintext,
        cache_ceiling,
    )
    .is_some()
    {
        return Ok(Budget::CacheLimitExhausted);
    }
    Ok(Budget::Fits(total_new))
}

async fn prior_bytes(connection: &mut PgConnection, plan: &Plan) -> Result<TierUploaded> {
    let incremental = plan.mode()? == CheckpointMode::Incremental;
    sqlx::query_as(include_str!("sql/plan_tier_bytes.sql"))
        .bind(incremental.then_some(&plan.id))
        .bind((!incremental).then_some(plan.base_id.as_ref()).flatten())
        .bind(&plan.id)
        .fetch_one(connection)
        .await
        .map_err(query("read per-tier uploaded checkpoint bytes"))
}
