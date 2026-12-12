//! Live pull-request head refresh for ready tasks and moved-head target updates.

use std::time::Duration;

use crate::policy::approved::Approved;
use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskState;
use afd_cron::{CancelCondition, ClaimedTimer, NewTimer, TimerOutcome, TimerStore, TimerType};
use jiff::Timestamp;
use sqlx::{PgConnection, types::Json};

use super::{
    DurableTaskRefusal, DurableTaskScope, DurableTasks,
    github::{BoundPr, LiveHead, StoredTarget},
    read, sql, transaction,
};
use crate::{Result, error::query};

/// Initial backoff delay after transient `HeadRefresh::Unavailable` (`M266_001` §4).
pub const HEAD_REFRESH_RETRY_INITIAL_SECS: u64 = 2;

/// Maximum backoff delay for `head_refresh_retry` timers (`M266_001` §4).
pub const HEAD_REFRESH_RETRY_MAX_SECS: u64 = 60;

/// Maximum retry timers armed for one generation before transitioning the task to `blocked`.
pub const HEAD_REFRESH_MAX_RETRIES: u32 = 5;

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

/// Outcome of scheduling a bounded retry after `HeadRefresh::Unavailable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadRefreshRetryOutcome {
    /// Armed a new `head_refresh_retry` timer for `attempt` (1-based) at `fire_at`.
    Scheduled {
        /// One-based retry attempt number (`1..=HEAD_REFRESH_MAX_RETRIES`).
        attempt: u32,
        /// Scheduled fire instant.
        fire_at: Timestamp,
    },
    /// An active retry timer was already armed for this generation.
    AlreadyScheduled,
    /// Retries reached `HEAD_REFRESH_MAX_RETRIES`; task transitioned to `blocked`.
    Blocked,
    /// Task was no longer `ready` when acquiring the row lock.
    Skipped,
}

#[derive(sqlx::FromRow)]
struct LockedReady {
    state: String,
    generation: i64,
}

/// Outcome of checking a ready pull-request task's live head before run issuance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadRefresh {
    /// Head is current, updated to the live commit, or the task has no pull request.
    Proceed,
    /// GitHub was unreachable; leave the task ready with its stored head unchanged.
    Unavailable,
}

#[derive(sqlx::FromRow)]
struct TaskTarget {
    status: String,
    target: Json<StoredTarget>,
}

/// Checks a ready pull-request task against GitHub before issuing its next run.
/// If the branch moved, advances the stored head and tree while keeping the
/// saved checkpoint untouched so the supervisor starts on a fresh checkout.
pub(super) async fn refresh(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    approved: &Approved,
) -> Result<HeadRefresh> {
    let Some(github) = tasks.dependencies.github.as_ref() else {
        return Ok(HeadRefresh::Proceed);
    };
    let Some(target) = ready_pr_target(tasks, scope, durable_task_id).await? else {
        return Ok(HeadRefresh::Proceed);
    };
    let binding = approved.repository_binding().ok().flatten();
    if target.within(binding.as_ref()).is_err() {
        return Ok(HeadRefresh::Proceed);
    }
    let session = match github
        .read_session_for_scope(scope, approved, &target.repository)
        .await
    {
        Ok(session) => session,
        Err(fault) if is_target_refusal(&fault) => return Ok(HeadRefresh::Proceed),
        Err(fault) => {
            log_unavailable(durable_task_id, &fault);
            return Ok(HeadRefresh::Unavailable);
        }
    };
    let moved = match target.live_head(&session).await {
        Ok(None) => return Ok(HeadRefresh::Proceed),
        Ok(Some(moved)) => moved,
        Err(fault) if is_target_refusal(&fault) => return Ok(HeadRefresh::Proceed),
        Err(fault) => {
            log_unavailable(durable_task_id, &fault);
            return Ok(HeadRefresh::Unavailable);
        }
    };
    commit_advance(tasks, scope, durable_task_id, &target.head, &moved).await?;
    Ok(HeadRefresh::Proceed)
}

/// Advances a task's stored head and tree inside an open transaction while
/// leaving `checkpoint_id` untouched. Returns whether the row moved.
pub(super) async fn advance_on(
    connection: &mut PgConnection,
    durable_task_id: &Uuid7,
    expected_head: &str,
    moved: &LiveHead,
) -> Result<bool> {
    let updated = sqlx::query(include_str!("sql/advance_target.sql"))
        .bind(durable_task_id)
        .bind(expected_head)
        .bind(&moved.head)
        .bind(&moved.tree)
        .execute(connection)
        .await
        .map_err(query("advance task target head to live commit"))?;
    Ok(updated.rows_affected() == 1)
}

async fn ready_pr_target(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
) -> Result<Option<BoundPr>> {
    let mut connection = tasks.runs.pool().acquire().await?;
    let row: Option<TaskTarget> = sqlx::query_as(include_str!("sql/target_status.sql"))
        .bind(durable_task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query("read ready task target for head refresh"))?;
    let Some(row) = row else {
        return Ok(None);
    };
    if row.status != DurableTaskState::Ready.as_str() {
        return Ok(None);
    }
    match row.target.0 {
        StoredTarget::ApiOnly => Ok(None),
        StoredTarget::ExistingPr(target) => Ok(Some(target)),
    }
}

async fn commit_advance(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    expected_head: &str,
    moved: &LiveHead,
) -> Result<()> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let _parent: Option<Uuid7> = sqlx::query_scalar(sql::LOCK_SCOPE)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(query("protect ready task head refresh parent"))?;
    sqlx::query(sql::LOCK_SCOPE_THREAD)
        .bind(&scope.fleet_id)
        .execute(&mut *tx)
        .await
        .map_err(query("serialize ready task head refresh"))?;
    let locked_state: Option<String> = sqlx::query_scalar(sql::LOCK_DURABLE_TASK)
        .bind(durable_task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(query("lock ready task for head refresh"))?;
    let changed = if locked_state.as_deref() == Some(DurableTaskState::Ready.as_str()) {
        advance_on(&mut tx, durable_task_id, expected_head, moved).await?
    } else {
        false
    };
    tx.commit()
        .await
        .map_err(query("commit ready task head refresh"))?;
    transaction::recycle(connection);
    if changed {
        if let Ok(snapshot) = read::read(tasks, scope, durable_task_id).await {
            tasks
                .publish_changed(scope, durable_task_id, snapshot.resource_version)
                .await;
        }
        let (event, durable_task_id, head, reason) = (
            "dt_target_head_moved",
            durable_task_id.as_str(),
            moved.head.as_str(),
            "head_refresh",
        );
        tracing::info!(event, durable_task_id, head, reason);
    }
    Ok(())
}

const fn is_target_refusal(fault: &crate::Error) -> bool {
    matches!(
        fault.kind(),
        crate::error::ErrorKind::DurableTaskRefused {
            reason: DurableTaskRefusal::InvalidTarget | DurableTaskRefusal::StaleState
        }
    )
}

/// Schedules a bounded exponential retry (`2s, 4s, 8s, 16s, 32s`, capped at `60s`) via
/// `loops.timers` after transient `HeadRefresh::Unavailable`, or transitions the task to
/// `blocked` once `HEAD_REFRESH_MAX_RETRIES` attempts have elapsed (`M266_001` §4).
pub(super) async fn schedule_retry(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    now: Timestamp,
) -> Result<HeadRefreshRetryOutcome> {
    const CONTEXT: &str = "schedule head refresh retry";
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let _parent: Option<Uuid7> = sqlx::query_scalar(sql::LOCK_SCOPE)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(query(CONTEXT))?;
    sqlx::query(sql::LOCK_SCOPE_THREAD)
        .bind(&scope.fleet_id)
        .execute(&mut *tx)
        .await
        .map_err(query(CONTEXT))?;
    let locked: Option<LockedReady> = sqlx::query_as(sql::LOCK_DURABLE_TASK)
        .bind(durable_task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(query(CONTEXT))?;
    let Some(locked) = locked else {
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(HeadRefreshRetryOutcome::Skipped);
    };
    if locked.state != DurableTaskState::Ready.as_str() {
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(HeadRefreshRetryOutcome::Skipped);
    }
    let prompt = format!("head_refresh_retry:{}", locked.generation);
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
    if total >= HEAD_REFRESH_MAX_RETRIES {
        mark_blocked_on(&mut tx, durable_task_id).await?;
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        notify_blocked(tasks, scope, durable_task_id).await;
        return Ok(HeadRefreshRetryOutcome::Blocked);
    }
    let delay = head_refresh_retry_delay(total);
    let fire_at = clock::after(now, delay);
    TimerStore::insert_on(
        &mut tx,
        tasks.runs.entropy(),
        NewTimer {
            id: None,
            workspace_id: Some(&scope.workspace_id),
            fleet_id: Some(&scope.fleet_id),
            thread_id: Some(&scope.fleet_id),
            schedule_id: None,
            durable_task_id: Some(durable_task_id),
            timer_type: TimerType::HeadRefreshRetry,
            prompt: &prompt,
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
    tx.commit().await.map_err(query(CONTEXT))?;
    transaction::recycle(connection);
    let subject = afd_bus::Subject::TimersWake;
    let publication = tasks.runs.streams().publish(&subject, "").await;
    afd_bus::observe_notification(&subject, publication);
    Ok(HeadRefreshRetryOutcome::Scheduled {
        attempt: total + 1,
        fire_at,
    })
}

async fn mark_blocked_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    durable_task_id: &Uuid7,
) -> Result<()> {
    const CONTEXT: &str = "block task after head refresh retries exhausted";
    sqlx::query(include_str!("report/sql/transition.sql"))
        .bind(durable_task_id)
        .bind(DurableTaskState::Blocked.as_str())
        .bind(false)
        .bind(afd_turns::Producer::DurableTaskContinuation.as_str())
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT))?;
    TimerStore::cancel_for_task_by_type(tx, durable_task_id, TimerType::HeadRefreshRetry).await?;
    Ok(())
}

async fn notify_blocked(tasks: &DurableTasks, scope: &DurableTaskScope, durable_task_id: &Uuid7) {
    if let Ok(snapshot) = read::read(tasks, scope, durable_task_id).await {
        tasks
            .publish_changed(scope, durable_task_id, snapshot.resource_version)
            .await;
    }
    let (event, durable_task_id, state, reason) = (
        "dt_transition",
        durable_task_id.as_str(),
        DurableTaskState::Blocked.as_str(),
        "head_refresh_unavailable",
    );
    tracing::warn!(event, durable_task_id, state, reason);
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
    let still_ready = ready_pr_target(tasks, &scope, task_id).await?.is_some();
    if !still_ready {
        return Ok(TimerOutcome::CancelledRace);
    }
    afd_cron::mark_fired_before_wake(tasks.runs.pool(), &timer.id, timer.fired_count).await?;
    afd_bus::wake::publish(&tasks.runs.streams(), fleet_id.clone()).await;
    Ok(TimerOutcome::Fired)
}

fn log_unavailable(durable_task_id: &Uuid7, fault: &crate::Error) {
    let (event, durable_task_id, error_code) = (
        "dt_head_refresh_unavailable",
        durable_task_id.as_str(),
        fault.code(),
    );
    tracing::warn!(event, durable_task_id, %error_code);
}
