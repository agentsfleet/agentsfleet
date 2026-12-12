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

/// Claim hold window placed on `loops.timers.fire_at` while a claimed timer
/// executes its handler before committing `fired_at` or its next fire instant.
/// If the replica crashes mid-dispatch, another replica reclaims the row after
/// this claim hold expires and turn admission deduplicates on `timer:{id}:{fired_count}`.
const DISPATCH_CLAIM_HOLD: Duration = Duration::from_secs(30);

const CONTEXT_CLAIM: &str = "claim due timers";

pub(super) use super::claim_completion::{
    complete_claim, release_failed_claim, reschedule_system_claim,
};
pub use super::claim_completion::{mark_cancelled_race, mark_fired_before_wake, next_due_delay};

/// Post-handler persistence action for a claimed timer, carrying the exact
/// `fire_at` stored when the claim hold was acquired so stale replicas cannot
/// overwrite newer progress or rewind `fired_count` after hold expiry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClaimCompletion {
    /// Already finalized during the claim transaction (periodic system timers).
    AlreadyFinalized,
    /// Mark terminally fired once handler admission succeeds if the claim hold still matches.
    StampFired { claimed_fire_at: jiff::Timestamp },
    /// Advance `fire_at` and `fired_count` once handler admission succeeds if the claim hold still matches.
    Reschedule {
        claimed_fire_at: jiff::Timestamp,
        next_at: jiff::Timestamp,
    },
}

impl ClaimCompletion {
    pub(super) const fn claimed_fire_at(self) -> Option<jiff::Timestamp> {
        match self {
            Self::AlreadyFinalized => None,
            Self::StampFired { claimed_fire_at }
            | Self::Reschedule {
                claimed_fire_at, ..
            } => Some(claimed_fire_at),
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

/// Claims up to [`CLAIM_BATCH_LIMIT`] due rows and finalizes each claimed row
/// immediately (stamping `fired_at` or advancing `fire_at`).
///
/// # Errors
/// Propagates datastore errors or unreadable rows without partial commits.
pub async fn claim_batch(database: &Db) -> Result<Vec<ClaimedTimer>> {
    let pending = claim_pending_batch(database).await?;
    for entry in &pending {
        complete_claim(database, entry).await?;
    }
    Ok(pending.into_iter().map(|entry| entry.timer).collect())
}

/// Claims up to [`CLAIM_BATCH_LIMIT`] due rows for [`super::TimerDispatcher`],
/// holding a recoverable claim hold on `one_shot`, `cron`, and on-demand system
/// rows so `fired_at` / next-schedule persistence happens only after handler delivery.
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
        claim_or_advance(tx, &row, timer_type, next_count, max_iterations, claimed_at).await?;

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

async fn claim_or_advance(
    tx: &mut Transaction<'_, Postgres>,
    row: &ClaimRow,
    timer_type: TimerType,
    next_count: u32,
    max_iterations: Option<u32>,
    claimed_at: jiff::Timestamp,
) -> Result<(bool, ClaimCompletion)> {
    let next_count_i32 = i32::try_from(next_count).unwrap_or(i32::MAX);
    let hold_until = claimed_at
        .checked_add(
            SignedDuration::try_from(DISPATCH_CLAIM_HOLD).unwrap_or(SignedDuration::from_secs(30)),
        )
        .unwrap_or(claimed_at);

    match timer_type {
        TimerType::OneShot
        | TimerType::ExpiryReaper
        | TimerType::ApprovalSweep
        | TimerType::HeadRefreshRetry => {
            let claimed_fire_at = reschedule(tx, row, hold_until, row.fired_count).await?;
            Ok((false, ClaimCompletion::StampFired { claimed_fire_at }))
        }
        TimerType::Cron => {
            let (exhausted, next_at) = next_cron_state(row, next_count, max_iterations, claimed_at);
            let claimed_fire_at = reschedule(tx, row, hold_until, row.fired_count).await?;
            let completion =
                next_at.map_or(ClaimCompletion::StampFired { claimed_fire_at }, |next_at| {
                    ClaimCompletion::Reschedule {
                        claimed_fire_at,
                        next_at,
                    }
                });
            Ok((exhausted, completion))
        }
        TimerType::WaitRecheck => {
            let interval = TimerType::WaitRecheck
                .system_recheck_interval()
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
