//! Bounded exponential retry timers for transient pull-request head refresh failures.

use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskState;
use afd_cron::{CancelCondition, ClaimedTimer, NewTimer, TimerOutcome, TimerStore, TimerType};
use jiff::Timestamp;

use super::{DurableTaskScope, DurableTasks, head, read, sql, transaction};
use crate::{Result, error::query};

/// Initial backoff delay after transient `HeadRefresh::Unavailable`.
pub const HEAD_REFRESH_RETRY_INITIAL_SECS: u64 = 2;

/// Maximum backoff delay for `head_refresh_retry` timers.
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

/// Schedules a bounded exponential retry (`2s, 4s, 8s, 16s, 32s`, capped at `60s`) via
/// `loops.timers` after transient `HeadRefresh::Unavailable`, or transitions the task to
/// `blocked` once `HEAD_REFRESH_MAX_RETRIES` attempts have elapsed.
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
    if total >= HEAD_REFRESH_MAX_RETRIES {
        mark_blocked_on(&mut tx, durable_task_id).await?;
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        notify_blocked(tasks, scope, durable_task_id).await;
        return Ok(HeadRefreshRetryOutcome::Blocked);
    }
    let fire_at = clock::after(now, head_refresh_retry_delay(total));
    insert_retry_timer(&mut tx, tasks, scope, durable_task_id, &prompt, fire_at).await?;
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

async fn mark_blocked_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    durable_task_id: &Uuid7,
) -> Result<()> {
    const CONTEXT: &str = "block task after head refresh retries exhausted";
    sqlx::query(include_str!("report/sql/transition.sql"))
        .bind(durable_task_id)
        .bind(DurableTaskState::Blocked.as_str())
        .bind(false)
        .bind([
            afd_turns::Producer::DurableTaskContinuation.as_str(),
            afd_turns::Producer::QuestionAnswer.as_str(),
        ])
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT))?;
    TimerStore::cancel_for_task_by_type(tx, durable_task_id, TimerType::HeadRefreshRetry).await?;
    Ok(())
}

async fn notify_blocked(tasks: &DurableTasks, scope: &DurableTaskScope, durable_task_id: &Uuid7) {
    match read::read(tasks, scope, durable_task_id).await {
        Ok(snapshot) => {
            tasks
                .publish_changed(scope, durable_task_id, snapshot.resource_version)
                .await;
        }
        Err(error) => {
            let (event, task_id, error_code) = (
                "dt_blocked_read_failed",
                durable_task_id.as_str(),
                error.code().as_str(),
            );
            tracing::warn!(event, durable_task_id = task_id, error_code);
        }
    }
    let (event, durable_task_id, state, reason, error_code) = (
        "dt_transition",
        durable_task_id.as_str(),
        DurableTaskState::Blocked.as_str(),
        "head_refresh_unavailable",
        af_core::error_code::DURABLE_TASK_LIMIT_EXHAUSTED.as_str(),
    );
    tracing::warn!(event, durable_task_id, state, reason, error_code);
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

#[cfg(test)]
mod tests {
    use af_core::id::Uuid7;
    use af_crypto::entropy::Entropy;
    use afd_turns::Turns;

    use super::notify_blocked;
    use crate::durable_task::{DurableTaskDependencies, DurableTaskScope, DurableTasks};
    use crate::run::test_dead;

    #[tokio::test]
    async fn notify_blocked_warns_when_read_fails() -> Result<(), Box<dyn std::error::Error>> {
        let capture = af_core::test_util::trace::Capture::install();
        let plane = test_dead::plane();
        let turns = Turns::new(
            afd_db::test_util::unreachable_db(),
            plane.runs.streams(),
            Entropy::new(),
        );
        let tasks = DurableTasks::new(
            plane.runs.clone(),
            turns,
            DurableTaskDependencies::from(&plane),
        );
        let id = Uuid7::parse("019f0000-0000-7000-8000-000000000001")?;
        let scope = DurableTaskScope {
            workspace_id: id.clone(),
            fleet_id: id.clone(),
        };
        notify_blocked(&tasks, &scope, &id).await;
        assert_eq!(
            capture
                .only("dt_blocked_read_failed")
                .field("durable_task_id"),
            Some(id.as_str())
        );
        Ok(())
    }
}
