//! Retry timers for a pull request GitHub would not let us read: the task stays
//! ready, and asks again until GitHub answers.

use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskState;
use afd_cron::{CancelCondition, ClaimedTimer, NewTimer, TimerOutcome, TimerStore, TimerType};
use jiff::Timestamp;

use super::{DurableTaskScope, DurableTasks, head, sql, transaction};
use crate::{Result, error::query};

/// Initial backoff delay after transient `HeadRefresh::Unavailable`.
pub const HEAD_REFRESH_RETRY_INITIAL_SECS: u64 = 2;

/// Maximum backoff delay for `head_refresh_retry` timers.
pub const HEAD_REFRESH_RETRY_MAX_SECS: u64 = 60;

/// Computes bounded exponential backoff (`2s, 4s, 8s, 16s, 32s`, capped at `60s`) for
/// zero-based `attempt`.
#[must_use]
pub const fn head_refresh_retry_delay(attempt: u32) -> Duration {
    let factor = match 1u64.checked_shl(attempt) {
        Some(v) => v,
        None => u64::MAX,
    };
    let secs = HEAD_REFRESH_RETRY_INITIAL_SECS.saturating_mul(factor);
    Duration::from_secs(if secs > HEAD_REFRESH_RETRY_MAX_SECS {
        HEAD_REFRESH_RETRY_MAX_SECS
    } else {
        secs
    })
}

/// Outcome of scheduling a retry after `HeadRefresh::Unavailable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadRefreshRetryOutcome {
    /// Armed a new `head_refresh_retry` timer for `attempt` (1-based) at `fire_at`.
    Scheduled {
        /// One-based retry attempt number.
        attempt: u32,
        /// Scheduled fire instant.
        fire_at: Timestamp,
    },
    /// An active retry timer was already armed for this generation.
    AlreadyScheduled,
    /// Task was no longer `ready` when acquiring the row lock.
    Skipped,
}

#[derive(sqlx::FromRow)]
struct LockedReady {
    state: String,
    generation: i64,
}

/// Schedules the next retry via `loops.timers` after `HeadRefresh::Unavailable`:
/// the wait doubles from `2s` to `60s` and stays there for as long as GitHub
/// cannot be read.
pub(super) async fn schedule_retry(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    now: Timestamp,
) -> Result<HeadRefreshRetryOutcome> {
    const CONTEXT: &str = "schedule head refresh retry";
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let Some(generation) = lock_ready_generation(&mut tx, scope, durable_task_id, CONTEXT).await?
    else {
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(HeadRefreshRetryOutcome::Skipped);
    };
    let prompt = format!("head_refresh_retry:{generation}");
    let (total, active) = TimerStore::count_for_task_prompt(
        &mut tx,
        durable_task_id,
        TimerType::HeadRefreshRetry,
        &prompt,
    )
    .await?;
    if active > 0 {
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(HeadRefreshRetryOutcome::AlreadyScheduled);
    }
    let fire_at = clock::after(now, head_refresh_retry_delay(total));
    insert_retry_timer(&mut tx, tasks, scope, durable_task_id, &prompt, fire_at).await?;
    tx.commit().await.map_err(query(CONTEXT))?;
    transaction::recycle(connection);
    let subject = afd_bus::Subject::TimersWake;
    let publication = tasks.runs.streams().publish(&subject, "").await;
    afd_bus::observe_notification(&subject, publication);
    Ok(HeadRefreshRetryOutcome::Scheduled {
        attempt: total.saturating_add(1),
        fire_at,
    })
}

async fn lock_ready_generation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    context: &'static str,
) -> Result<Option<i64>> {
    let _parent: Option<Uuid7> = sqlx::query_scalar(sql::LOCK_SCOPE)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query(context))?;
    sqlx::query(sql::LOCK_SCOPE_THREAD)
        .bind(&scope.fleet_id)
        .execute(&mut **tx)
        .await
        .map_err(query(context))?;
    let locked: Option<LockedReady> = sqlx::query_as(sql::LOCK_DURABLE_TASK)
        .bind(durable_task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query(context))?;
    Ok(locked
        .filter(|row| row.state == DurableTaskState::Ready.as_str())
        .map(|row| row.generation))
}

async fn insert_retry_timer(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    prompt: &str,
    fire_at: Timestamp,
) -> Result<()> {
    TimerStore::insert_on(
        tx,
        tasks.runs.entropy(),
        NewTimer {
            id: None,
            workspace_id: Some(&scope.workspace_id),
            fleet_id: Some(&scope.fleet_id),
            thread_id: Some(&scope.fleet_id),
            schedule_id: None,
            durable_task_id: Some(durable_task_id),
            timer_type: TimerType::HeadRefreshRetry,
            prompt,
            fire_at,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: true,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        },
    )
    .await?;
    Ok(())
}

/// Handles a claimed `head_refresh_retry` timer by waking the owning fleet if the task is still `ready`.
pub(super) async fn handle_retry_timer(
    tasks: &DurableTasks,
    timer: &ClaimedTimer,
) -> Result<TimerOutcome> {
    let (Some(workspace_id), Some(fleet_id), Some(task_id)) = (
        timer.workspace_id.as_ref(),
        timer.fleet_id.as_ref(),
        timer.durable_task_id.as_ref(),
    ) else {
        return Ok(TimerOutcome::CancelledRace);
    };
    let scope = DurableTaskScope {
        workspace_id: workspace_id.clone(),
        fleet_id: fleet_id.clone(),
    };
    let still_ready = head::ready_pr_target(tasks, &scope, task_id)
        .await?
        .is_some();
    if !still_ready {
        return Ok(TimerOutcome::CancelledRace);
    }
    afd_cron::mark_fired_before_wake(tasks.runs.pool(), &timer.id, timer.fired_count).await?;
    afd_bus::wake::publish(&tasks.runs.streams(), fleet_id.clone()).await;
    Ok(TimerOutcome::Fired)
}
