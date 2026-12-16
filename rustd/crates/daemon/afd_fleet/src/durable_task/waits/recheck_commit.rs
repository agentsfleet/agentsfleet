//! Short out-of-transaction DB commit helpers for `wait_recheck` transitions.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_cron::{TimerOutcome, TimerStore, TimerType};

use crate::error::{Result, query};

use super::super::{
    DurableTaskScope, DurableTasks,
    continuation::Continuation,
    github::{BoundPr, LiveHead},
    guard, head, read, row, sql, transaction,
};
use super::wake::HEARING;

const CONTEXT_RECHECK: &str = "recheck durable task wait";

pub(super) async fn block_waiting(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    expected_head: &str,
    reason: &'static str,
) -> Result<TimerOutcome> {
    let still_waiting = commit_block_waiting(tasks, scope, task_id, expected_head).await?;
    if !still_waiting {
        return Ok(TimerOutcome::CancelledRace);
    }
    publish_blocked(tasks, scope, task_id, reason).await;
    Ok(TimerOutcome::Fired)
}

async fn commit_block_waiting(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    expected_head: &str,
) -> Result<bool> {
    let mut conn = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut conn).await?;
    guard::scope(&mut tx, scope).await?;
    let live: Option<String> = sqlx::query_scalar(include_str!("sql/lock_live_wait.sql"))
        .bind(task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(expected_head)
        .fetch_optional(&mut *tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    let still_waiting = live.as_deref().is_some_and(|s| HEARING.contains(&s));
    if still_waiting {
        sqlx::query(include_str!("../report/sql/transition.sql"))
            .bind(task_id)
            .bind(DurableTaskState::Blocked.as_str())
            .bind(false)
            .bind([
                afd_turns::Producer::DurableTaskContinuation.as_str(),
                afd_turns::Producer::QuestionAnswer.as_str(),
            ])
            .execute(&mut *tx)
            .await
            .map_err(query(CONTEXT_RECHECK))?;
        TimerStore::cancel_for_task_by_type(&mut tx, task_id, TimerType::WaitRecheck).await?;
        tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    } else {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
    }
    transaction::recycle(conn);
    Ok(still_waiting)
}

async fn publish_blocked(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    reason: &'static str,
) {
    match read::read(tasks, scope, task_id).await {
        Ok(snapshot) => {
            tasks
                .publish_changed(scope, task_id, snapshot.resource_version)
                .await;
        }
        Err(error) => {
            let (event, durable_task_id, error_code) = (
                "dt_block_publish_read_failed",
                task_id.as_str(),
                error.code().as_str(),
            );
            tracing::warn!(event, durable_task_id, error_code, reason);
        }
    }
    let (event, durable_task_id, state) = (
        "dt_transition",
        task_id.as_str(),
        DurableTaskState::Blocked.as_str(),
    );
    tracing::info!(event, durable_task_id, state, reason);
}

pub(super) async fn wake_moved_head(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
) -> Result<TimerOutcome> {
    let base = Continuation::read_next(tasks, scope, task_id, CONTEXT_RECHECK).await?;
    let delivery = format!("head_moved:{}:{}", moved.head, base.generation());
    let continuation = base.woken_by(task_id, &delivery);
    let prepared = tasks.turns.prepare(continuation.turn()).await?;
    let Some((generation, resource_version)) =
        commit_moved_head(tasks, scope, task_id, target, moved, prepared).await?
    else {
        return Ok(TimerOutcome::CancelledRace);
    };
    let version = row::counter(resource_version, "resource version")?;
    tasks.publish_changed(scope, task_id, version).await;
    continuation.confirm(tasks).await;
    let (event, durable_task_id, state, reason) = (
        "dt_transition",
        task_id.as_str(),
        DurableTaskState::Ready.as_str(),
        "head_moved",
    );
    tracing::info!(event, durable_task_id, generation, state, reason);
    Ok(TimerOutcome::Fired)
}

async fn commit_moved_head(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
    prepared: afd_turns::PreparedTurn<'_>,
) -> Result<Option<(i64, i64)>> {
    let mut conn = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut conn).await?;
    guard::scope(&mut tx, scope).await?;
    let woken: Option<(i64, i64)> = sqlx::query_as(include_str!("sql/wake.sql"))
        .bind(task_id)
        .bind(&target.head)
        .bind(DurableTaskState::Ready.as_str())
        .bind(HEARING.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    let Some((generation, resource_version)) = woken else {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(None);
    };
    let bound = stage_moved_head(&mut tx, tasks, task_id, target, moved, prepared).await?;
    if !bound {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(None);
    }
    tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    transaction::recycle(conn);
    Ok(Some((generation, resource_version)))
}

async fn stage_moved_head(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
    prepared: afd_turns::PreparedTurn<'_>,
) -> Result<bool> {
    let _ = head::advance_on(&mut *tx, task_id, &target.head, moved).await?;
    super::super::continuation::retire(&mut *tx, task_id).await?;
    TimerStore::cancel_for_task_by_type(&mut *tx, task_id, TimerType::WaitRecheck).await?;
    let admitted = tasks
        .turns
        .stage_for_lane(&mut *tx, prepared, task_id)
        .await?;
    if admitted.replayed {
        return Ok(false);
    }
    sqlx::query(sql::BIND_TURN)
        .bind(task_id)
        .bind(&admitted.stored.id)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::IDLE)
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    Ok(true)
}
