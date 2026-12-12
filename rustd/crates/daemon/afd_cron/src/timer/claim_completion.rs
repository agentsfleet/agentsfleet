//! Post-handler completion, rescheduling, release, cancellation-race, and
//! next-due delay queries for claimed `loops.timers` rows.

use std::time::Duration;

use af_core::id::Uuid7;
use afd_db::Db;
use jiff_sqlx::ToSqlx as _;

use super::claim::{ClaimCompletion, PendingClaim};
use super::sql as queries;
use crate::error::{Result, query};

/// Retry backoff applied when releasing a timer claim after transient handler failure.
const RELEASE_RETRY_BACKOFF: Duration = Duration::from_secs(1);

const CONTEXT_COMPLETE: &str = "complete claimed timer";
const CONTEXT_RELEASE: &str = "release failed timer claim";
const CONTEXT_NEXT_DUE: &str = "read next due timer";
const CONTEXT_CANCEL_RACE: &str = "mark timer cancelled race";

/// Persists final `fired_at` or next recurring `fire_at` once handler delivery
/// succeeds, guarded by the claimed `(claimed_fire_at, prior_count)` state.
pub(super) async fn complete_claim(database: &Db, pending: &PendingClaim) -> Result<()> {
    let next_count = i32::try_from(pending.timer.fired_count).unwrap_or(i32::MAX);
    match pending.completion {
        ClaimCompletion::AlreadyFinalized => Ok(()),
        ClaimCompletion::StampFired { claimed_fire_at } => {
            let mut conn = database.acquire().await?;
            sqlx::query(queries::STAMP_FIRED)
                .bind(&pending.timer.id)
                .bind(next_count)
                .bind(claimed_fire_at.to_sqlx())
                .bind(pending.prior_count)
                .execute(&mut *conn)
                .await
                .map_err(query(CONTEXT_COMPLETE))?;
            Ok(())
        }
        ClaimCompletion::Reschedule {
            claimed_fire_at,
            next_at,
        } => {
            let mut conn = database.acquire().await?;
            sqlx::query(queries::RESCHEDULE_CLAIMED)
                .bind(&pending.timer.id)
                .bind(next_at.to_sqlx())
                .bind(next_count)
                .bind(claimed_fire_at.to_sqlx())
                .bind(pending.prior_count)
                .execute(&mut *conn)
                .await
                .map_err(query(CONTEXT_COMPLETE))?;
            Ok(())
        }
    }
}

/// Re-arms a claimed system timer at `next_at` (preserving any earlier concurrent
/// wake written during handler execution) so it stays live with `fired_at IS NULL`.
pub(super) async fn reschedule_system_claim(
    database: &Db,
    pending: &PendingClaim,
    next_at: jiff::Timestamp,
) -> Result<()> {
    let Some(claimed_fire_at) = pending.completion.claimed_fire_at() else {
        return Ok(());
    };
    let next_count = i32::try_from(pending.timer.fired_count).unwrap_or(i32::MAX);
    let mut conn = database.acquire().await?;
    sqlx::query(queries::RESCHEDULE_SYSTEM_CLAIM)
        .bind(&pending.timer.id)
        .bind(next_at.to_sqlx())
        .bind(next_count)
        .bind(claimed_fire_at.to_sqlx())
        .bind(pending.prior_count)
        .execute(&mut *conn)
        .await
        .map_err(query(CONTEXT_COMPLETE))?;
    Ok(())
}

/// Releases a claimed hold on handler error only while `(claimed_fire_at, prior_count)` matches.
/// Returns `true` if a claimed row was actually released back to pending state.
pub(super) async fn release_failed_claim(database: &Db, pending: &PendingClaim) -> Result<bool> {
    if let Some(claimed_fire_at) = pending.completion.claimed_fire_at() {
        let mut conn = database.acquire().await?;
        let updated = sqlx::query(queries::RELEASE_CLAIMED)
            .bind(&pending.timer.id)
            .bind(claimed_fire_at.to_sqlx())
            .bind(pending.prior_count)
            .bind(RELEASE_RETRY_BACKOFF.as_secs_f64())
            .execute(&mut *conn)
            .await
            .map_err(query(CONTEXT_RELEASE))?;
        return Ok(updated.rows_affected() > 0);
    }
    Ok(false)
}

/// Stamps `fired_at = now()` on a one-shot timer before post-read wake
/// publication so woken callers immediately observe `active = 0`.
///
/// # Errors
/// Propagates datastore failures.
pub async fn mark_fired_before_wake(
    database: &Db,
    timer_id: &Uuid7,
    fired_count: u32,
) -> Result<()> {
    let next_count = i32::try_from(fired_count).unwrap_or(i32::MAX);
    let mut conn = database.acquire().await?;
    sqlx::query(queries::MARK_FIRED_NOW)
        .bind(timer_id)
        .bind(next_count)
        .execute(&mut *conn)
        .await
        .map_err(query(CONTEXT_COMPLETE))?;
    Ok(())
}

/// Stamps `cancelled_at` after a post-claim race found the owning fleet archived or deleted.
///
/// # Errors
/// Propagates datastore failures.
pub async fn mark_cancelled_race(database: &Db, timer_id: &Uuid7) -> Result<()> {
    let mut conn = database.acquire().await?;
    sqlx::query(queries::MARK_CANCELLED_RACE)
        .bind(timer_id)
        .execute(&mut *conn)
        .await
        .map_err(query(CONTEXT_CANCEL_RACE))?;
    Ok(())
}

/// Reads exact `MIN(fire_at) - statement_timestamp()`, returning `None` when no active
/// timer exists so the dispatcher sleeps indefinitely with zero idle SQL polling.
///
/// # Errors
/// Propagates datastore failures.
pub async fn next_due_delay(database: &Db) -> Result<Option<Duration>> {
    let mut conn = database.acquire().await?;
    let delay_secs: Option<f64> = sqlx::query_scalar(queries::NEXT_DUE_DELAY)
        .fetch_one(&mut *conn)
        .await
        .map_err(query(CONTEXT_NEXT_DUE))?;
    let Some(secs) = delay_secs else {
        return Ok(None);
    };
    if secs <= 0.0 || !secs.is_finite() {
        return Ok(Some(Duration::ZERO));
    }
    Ok(Some(Duration::from_secs_f64(secs)))
}
