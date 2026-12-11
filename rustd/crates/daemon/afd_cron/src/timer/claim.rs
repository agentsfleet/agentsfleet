//! Short-transaction `FOR UPDATE SKIP LOCKED` timer claiming and adaptive poll reads.

use std::time::Duration;

use af_core::id::Uuid7;
use afd_db::Db;
use jiff::SignedDuration;
use jiff_sqlx::ToSqlx as _;
use sqlx::{Connection as _, Postgres, Transaction};

use super::jitter::next_cron_fire;
use super::model::{ClaimedTimer, TimerType};
use super::sql as queries;
use crate::error::{Result, query, row_unreadable};
use crate::model::DEFAULT_TIMEZONE;

/// Maximum due timers claimed in one short PostgreSQL transaction.
pub const CLAIM_BATCH_LIMIT: i64 = 64;

/// Lease window held on `thread.timers.fire_at` while a claimed turn-admitting
/// timer (`one_shot` or `cron`) executes its handler before committing
/// `fired_at` or its next cron fire instant. If the replica crashes mid-dispatch,
/// another replica reclaims the row after this lease expires and turn admission
/// deduplicates on `timer:{id}:{fired_count}`.
const DISPATCH_CLAIM_LEASE: Duration = Duration::from_secs(30);

const CONTEXT_CLAIM: &str = "claim due timers";
const CONTEXT_COMPLETE: &str = "complete claimed timer";
const CONTEXT_RELEASE: &str = "release failed timer claim";
const CONTEXT_NEXT_DUE: &str = "read next due timer";
const CONTEXT_CANCEL_RACE: &str = "mark timer cancelled race";

/// Post-handler persistence action for a leased timer claim, carrying the exact
/// `fire_at` stored when the lease was acquired so stale replicas cannot
/// overwrite newer progress or rewind `fired_count` after lease expiry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClaimCompletion {
    /// Already finalized during the claim transaction (periodic system timers).
    AlreadyFinalized,
    /// Mark terminally fired once handler admission succeeds if the lease still matches.
    StampFired { leased_fire_at: jiff::Timestamp },
    /// Advance `fire_at` and `fired_count` once handler admission succeeds if the lease still matches.
    Reschedule {
        leased_fire_at: jiff::Timestamp,
        next_at: jiff::Timestamp,
    },
}

impl ClaimCompletion {
    const fn leased_fire_at(self) -> Option<jiff::Timestamp> {
        match self {
            Self::AlreadyFinalized => None,
            Self::StampFired { leased_fire_at } | Self::Reschedule { leased_fire_at, .. } => {
                Some(leased_fire_at)
            }
        }
    }
}

/// Claimed timer paired with its post-handler completion state.
#[derive(Debug, Clone)]
pub(super) struct PendingClaim {
    pub(super) timer: ClaimedTimer,
    pub(super) prior_count: i32,
    pub(super) completion: ClaimCompletion,
}

#[derive(Debug, sqlx::FromRow)]
struct ClaimRow {
    id: Uuid7,
    workspace_id: Option<Uuid7>,
    fleet_id: Option<Uuid7>,
    thread_id: Option<Uuid7>,
    schedule_id: Option<Uuid7>,
    durable_task_id: Option<Uuid7>,
    timer_type: String,
    prompt: String,
    fire_at: jiff_sqlx::Timestamp,
    cron_expression: Option<String>,
    timezone: Option<String>,
    exact_timing: bool,
    max_iterations: Option<i32>,
    fired_count: i32,
    daemon: bool,
    claimed_at: jiff_sqlx::Timestamp,
}

/// Claims up to [`CLAIM_BATCH_LIMIT`] due rows in one short `FOR UPDATE SKIP LOCKED`
/// transaction, advancing recurring/system `fire_at` or stamping `fired_at` before commit.
///
/// # Errors
/// Propagates datastore errors or unreadable rows without partial commits.
pub async fn claim_batch(database: &Db) -> Result<Vec<ClaimedTimer>> {
    let pending = claim_pending_batch(database).await?;
    Ok(pending.into_iter().map(|entry| entry.timer).collect())
}

/// Claims up to [`CLAIM_BATCH_LIMIT`] due rows for [`super::TimerDispatcher`],
/// holding a recoverable lease on `one_shot` and `cron` rows so `fired_at` /
/// next-schedule persistence happens only after turn admission succeeds.
pub(super) async fn claim_pending_batch(database: &Db) -> Result<Vec<PendingClaim>> {
    let mut conn = database.acquire().await?;
    let mut tx = conn.begin().await.map_err(query(CONTEXT_CLAIM))?;
    let rows: Vec<ClaimRow> = sqlx::query_as(queries::CLAIM_DUE_TIMERS)
        .bind(CLAIM_BATCH_LIMIT)
        .fetch_all(&mut *tx)
        .await
        .map_err(query(CONTEXT_CLAIM))?;
    if rows.is_empty() {
        tx.commit().await.map_err(query(CONTEXT_CLAIM))?;
        return Ok(Vec::new());
    }
    let mut claimed = Vec::with_capacity(rows.len());
    for row in rows {
        claimed.push(advance_row(&mut tx, row).await?);
    }
    tx.commit().await.map_err(query(CONTEXT_CLAIM))?;
    Ok(claimed)
}

async fn advance_row(tx: &mut Transaction<'_, Postgres>, row: ClaimRow) -> Result<PendingClaim> {
    let timer_type =
        TimerType::parse(&row.timer_type).ok_or_else(|| row_unreadable("timer_type"))?;
    let prior_count_i32 = row.fired_count;
    let prior_count =
        u32::try_from(prior_count_i32).map_err(|_range| row_unreadable("fired_count"))?;
    let next_count = prior_count.saturating_add(1);
    let max_iterations = row
        .max_iterations
        .map(|v| u32::try_from(v).map_err(|_range| row_unreadable("max_iterations")))
        .transpose()?;
    let claimed_at = row.claimed_at.to_jiff();
    let (exhausted, completion) =
        lease_or_advance(tx, &row, timer_type, next_count, max_iterations, claimed_at).await?;

    Ok(PendingClaim {
        timer: ClaimedTimer {
            id: row.id,
            workspace_id: row.workspace_id,
            fleet_id: row.fleet_id,
            thread_id: row.thread_id,
            schedule_id: row.schedule_id,
            durable_task_id: row.durable_task_id,
            timer_type,
            prompt: row.prompt,
            fire_at: row.fire_at.to_jiff(),
            claimed_at,
            exact_timing: row.exact_timing,
            max_iterations,
            fired_count: next_count,
            daemon: row.daemon,
            exhausted,
        },
        prior_count: prior_count_i32,
        completion,
    })
}

async fn lease_or_advance(
    tx: &mut Transaction<'_, Postgres>,
    row: &ClaimRow,
    timer_type: TimerType,
    next_count: u32,
    max_iterations: Option<u32>,
    claimed_at: jiff::Timestamp,
) -> Result<(bool, ClaimCompletion)> {
    let next_count_i32 = i32::try_from(next_count).unwrap_or(i32::MAX);
    let lease_until = claimed_at
        .checked_add(
            SignedDuration::try_from(DISPATCH_CLAIM_LEASE).unwrap_or(SignedDuration::from_secs(30)),
        )
        .unwrap_or(claimed_at);

    match timer_type {
        TimerType::OneShot | TimerType::LeaseReaper | TimerType::ApprovalSweep => {
            let leased_fire_at = reschedule(tx, row, lease_until, row.fired_count).await?;
            Ok((false, ClaimCompletion::StampFired { leased_fire_at }))
        }
        TimerType::HeadRefreshRetry => {
            stamp_fired(tx, row, next_count_i32).await?;
            Ok((false, ClaimCompletion::AlreadyFinalized))
        }
        TimerType::Cron => {
            let (exhausted, next_at) = next_cron_state(row, next_count, max_iterations, claimed_at);
            let leased_fire_at = reschedule(tx, row, lease_until, row.fired_count).await?;
            let completion =
                next_at.map_or(ClaimCompletion::StampFired { leased_fire_at }, |next_at| {
                    ClaimCompletion::Reschedule {
                        leased_fire_at,
                        next_at,
                    }
                });
            Ok((exhausted, completion))
        }
        TimerType::WaitRecheck => {
            let interval = TimerType::WaitRecheck
                .system_lease_interval()
                .unwrap_or(Duration::from_secs(30));
            let signed =
                SignedDuration::try_from(interval).unwrap_or(SignedDuration::from_secs(30));
            let next_at = claimed_at.checked_add(signed).unwrap_or(claimed_at);
            reschedule(tx, row, next_at, next_count_i32).await?;
            Ok((false, ClaimCompletion::AlreadyFinalized))
        }
    }
}

fn next_cron_state(
    row: &ClaimRow,
    next_count: u32,
    max_iterations: Option<u32>,
    claimed_at: jiff::Timestamp,
) -> (bool, Option<jiff::Timestamp>) {
    if max_iterations.is_some_and(|max| next_count >= max) {
        return (true, None);
    }
    let tz = row.timezone.as_deref().unwrap_or(DEFAULT_TIMEZONE);
    let next_at = row.cron_expression.as_deref().and_then(|cron| {
        next_cron_fire(&row.id, next_count, cron, tz, claimed_at, row.exact_timing)
    });
    (next_at.is_none(), next_at)
}

/// Persists final `fired_at` or next recurring `fire_at` once handler delivery
/// succeeds, guarded by the claimed `(leased_fire_at, prior_count)` state.
pub(super) async fn complete_claim(database: &Db, pending: &PendingClaim) -> Result<()> {
    let next_count = i32::try_from(pending.timer.fired_count).unwrap_or(i32::MAX);
    match pending.completion {
        ClaimCompletion::AlreadyFinalized => Ok(()),
        ClaimCompletion::StampFired { leased_fire_at } => {
            let mut conn = database.acquire().await?;
            sqlx::query(queries::STAMP_FIRED)
                .bind(&pending.timer.id)
                .bind(next_count)
                .bind(leased_fire_at.to_sqlx())
                .bind(pending.prior_count)
                .execute(&mut *conn)
                .await
                .map_err(query(CONTEXT_COMPLETE))?;
            Ok(())
        }
        ClaimCompletion::Reschedule {
            leased_fire_at,
            next_at,
        } => {
            let mut conn = database.acquire().await?;
            sqlx::query(queries::RESCHEDULE_CLAIMED)
                .bind(&pending.timer.id)
                .bind(next_at.to_sqlx())
                .bind(next_count)
                .bind(leased_fire_at.to_sqlx())
                .bind(pending.prior_count)
                .execute(&mut *conn)
                .await
                .map_err(query(CONTEXT_COMPLETE))?;
            Ok(())
        }
    }
}

/// Re-arms a leased system timer at `next_at` (preserving any earlier concurrent
/// wake written during handler execution) so it stays live with `fired_at IS NULL`.
pub(super) async fn reschedule_system_claim(
    database: &Db,
    pending: &PendingClaim,
    next_at: jiff::Timestamp,
) -> Result<()> {
    let Some(leased_fire_at) = pending.completion.leased_fire_at() else {
        return Ok(());
    };
    let next_count = i32::try_from(pending.timer.fired_count).unwrap_or(i32::MAX);
    let mut conn = database.acquire().await?;
    sqlx::query(queries::RESCHEDULE_SYSTEM_CLAIM)
        .bind(&pending.timer.id)
        .bind(next_at.to_sqlx())
        .bind(next_count)
        .bind(leased_fire_at.to_sqlx())
        .bind(pending.prior_count)
        .execute(&mut *conn)
        .await
        .map_err(query(CONTEXT_COMPLETE))?;
    Ok(())
}

/// Releases a leased claim on handler error only while `(leased_fire_at, prior_count)` matches.
/// Returns `true` if a leased row was actually released back to pending state.
pub(super) async fn release_failed_claim(database: &Db, pending: &PendingClaim) -> Result<bool> {
    if let Some(leased_fire_at) = pending.completion.leased_fire_at() {
        let mut conn = database.acquire().await?;
        let updated = sqlx::query(queries::RELEASE_CLAIMED)
            .bind(&pending.timer.id)
            .bind(leased_fire_at.to_sqlx())
            .bind(pending.prior_count)
            .execute(&mut *conn)
            .await
            .map_err(query(CONTEXT_RELEASE))?;
        return Ok(updated.rows_affected() > 0);
    }
    Ok(false)
}

async fn stamp_fired(
    tx: &mut Transaction<'_, Postgres>,
    row: &ClaimRow,
    fired_count: i32,
) -> Result<()> {
    sqlx::query(queries::STAMP_FIRED)
        .bind(&row.id)
        .bind(fired_count)
        .bind(row.fire_at)
        .bind(row.fired_count)
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT_CLAIM))?;
    Ok(())
}

async fn reschedule(
    tx: &mut Transaction<'_, Postgres>,
    row: &ClaimRow,
    fire_at: jiff::Timestamp,
    fired_count: i32,
) -> Result<jiff::Timestamp> {
    let stored: jiff_sqlx::Timestamp = sqlx::query_scalar(queries::RESCHEDULE_CLAIMED)
        .bind(&row.id)
        .bind(fire_at.to_sqlx())
        .bind(fired_count)
        .bind(row.fire_at)
        .bind(row.fired_count)
        .fetch_one(&mut **tx)
        .await
        .map_err(query(CONTEXT_CLAIM))?;
    Ok(stored.to_jiff())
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
