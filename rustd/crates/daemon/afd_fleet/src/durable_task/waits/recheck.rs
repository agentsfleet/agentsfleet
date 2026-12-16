//! Out-of-transaction `wait_recheck` fallback and PR head-move / PR-close healing.
//!
//! Healthy GitHub webhook deliveries wake `Waiting` tasks and cancel their
//! `wait_recheck` timer before it ever fires (zero GitHub API calls). When a
//! webhook is dropped, `recheck_wait` heals the wait on a sparse backoff
//! (`60s -> 5m -> 15m -> 30m`) with zero database connection held during HTTP (`CNX`).

use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskState;
use afd_cron::{ClaimedTimer, TimerOutcome, TimerStore, TimerType};
use sqlx::types::Json;

use crate::error::{Result, query};
use crate::policy::approved::Approved;

use super::super::{
    DurableTaskScope, DurableTasks,
    continuation::Continuation,
    github::{BoundPr, LiveHead, StoredTarget, status::Snapshot},
    guard, head, read, row, sql, transaction,
};
use super::wake::{HEARING, on_recheck};
use super::{EMPTY_CHECKS_MAX_PROBES, wait_recheck_delay};

const CONTEXT_RECHECK: &str = "recheck durable task wait";

#[derive(sqlx::FromRow)]
struct RecheckRow {
    workspace_id: Uuid7,
    fleet_id: Uuid7,
    status: String,
    generation: i64,
    target: Json<StoredTarget>,
    wait_expected_head: Option<String>,
    wait_cancelled_at: Option<jiff_sqlx::Timestamp>,
}

/// Handles a claimed `wait_recheck` timer strictly out-of-transaction (`CNX`):
/// 1. Short read acquires target & approved scope, then drops the DB connection.
/// 2. Calls GitHub HTTP with zero database connection held.
/// 3. Commits wake / head-move / block / sparse reschedule in a short transaction.
pub(in crate::durable_task) async fn recheck_wait(
    tasks: &DurableTasks,
    timer: &ClaimedTimer,
) -> Result<TimerOutcome> {
    let Some(task_id) = timer.durable_task_id.as_ref() else {
        cancel_timer_once(tasks, &timer.id).await?;
        return Ok(TimerOutcome::CancelledRace);
    };
    let Some(github) = tasks.dependencies.github.as_ref() else {
        return Ok(TimerOutcome::Fired);
    };
    let Some((scope, generation, target, approved)) =
        load_active_wait(tasks, task_id, &timer.id).await?
    else {
        return Ok(TimerOutcome::CancelledRace);
    };

    let session = github
        .read_session_for_scope(&scope, &approved, &target.repository)
        .await?;
    recheck_with_session(
        tasks,
        &scope,
        task_id,
        &target,
        generation,
        &session,
        Some(timer),
    )
    .await
}

/// Reads live PR status & checks over an already-minted GitHub session and commits
/// wake / head-move / block / sparse reschedule. Shared by immediate post-arm
/// `PreparedReport::recheck` and sparse `wait_recheck` timers.
pub(in crate::durable_task) async fn recheck_with_session(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    generation: u64,
    session: &super::super::github::ReadSession,
    timer: Option<&ClaimedTimer>,
) -> Result<TimerOutcome> {
    let snapshot = session.status(target).await?;
    let moved = if snapshot.open && snapshot.head != target.head {
        target.live_head(session).await?
    } else {
        None
    };
    settle_recheck(
        tasks,
        scope,
        task_id,
        target,
        generation,
        &snapshot,
        moved.as_ref(),
        timer,
    )
    .await
}

/// Reconciles an already-read post-arm `Snapshot` against `fleet.tasks`.
#[expect(
    clippy::too_many_arguments,
    reason = "shared out-of-tx commit helper for both post-arm recheck and timer recheck_wait"
)]
async fn settle_recheck(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    generation: u64,
    snapshot: &Snapshot,
    moved: Option<&LiveHead>,
    timer: Option<&ClaimedTimer>,
) -> Result<TimerOutcome> {
    if !snapshot.open {
        block_waiting(tasks, scope, task_id, &target.head, "pr_closed", timer).await?;
        return Ok(TimerOutcome::Fired);
    }
    if snapshot.head != target.head {
        match moved {
            Some(live) => wake_moved_head(tasks, scope, task_id, target, live, timer).await?,
            None => block_waiting(tasks, scope, task_id, &target.head, "pr_closed", timer).await?,
        }
        return Ok(TimerOutcome::Fired);
    }

    update_wait_checks(tasks, task_id, &target.head, &snapshot.checks).await?;
    if snapshot.wait_settled(target) {
        let woke = on_recheck(tasks, scope, task_id, target, generation).await?;
        if woke && let Some(t) = timer {
            cancel_timer_once(tasks, &t.id).await?;
        }
        return Ok(TimerOutcome::Fired);
    }

    if let Some(t) = timer {
        if snapshot.checks.is_empty() && t.fired_count >= EMPTY_CHECKS_MAX_PROBES {
            block_waiting(tasks, scope, task_id, &target.head, "no_checks", Some(t)).await?;
            return Ok(TimerOutcome::Fired);
        }
        let next_at = clock::after(clock::now(), wait_recheck_delay(t.fired_count));
        return Ok(TimerOutcome::RescheduleAt(next_at));
    }
    Ok(TimerOutcome::Fired)
}

async fn load_active_wait(
    tasks: &DurableTasks,
    task_id: &Uuid7,
    timer_id: &Uuid7,
) -> Result<Option<(DurableTaskScope, u64, BoundPr, Approved)>> {
    let mut conn = tasks.runs.pool().acquire().await?;
    let row: Option<RecheckRow> = sqlx::query_as(include_str!("sql/select_for_recheck.sql"))
        .bind(task_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    let Some(row) = row else {
        let _ = TimerStore::cancel_by_id(&mut conn, timer_id).await?;
        return Ok(None);
    };
    let StoredTarget::ExistingPr(target) = row.target.0 else {
        let _ = TimerStore::cancel_by_id(&mut conn, timer_id).await?;
        return Ok(None);
    };
    let active = HEARING.contains(&row.status.as_str())
        && row.wait_cancelled_at.is_none()
        && row.wait_expected_head.as_deref() == Some(target.head.as_str());
    if !active {
        let _ = TimerStore::cancel_by_id(&mut conn, timer_id).await?;
        return Ok(None);
    }
    let scope = DurableTaskScope {
        workspace_id: row.workspace_id,
        fleet_id: row.fleet_id,
    };
    let generation = row::counter(row.generation, "generation")?;
    let approved = Approved::read_on(&mut conn, &scope.fleet_id).await?;
    Ok(Some((scope, generation, target, approved)))
}

async fn update_wait_checks(
    tasks: &DurableTasks,
    task_id: &Uuid7,
    head_sha: &str,
    checks: &[af_wire::durable_task::DurableTaskCheck],
) -> Result<()> {
    let mut conn = tasks.runs.pool().acquire().await?;
    sqlx::query(include_str!("sql/update_checks.sql"))
        .bind(task_id)
        .bind(head_sha)
        .bind(Json(checks))
        .execute(&mut *conn)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    Ok(())
}

async fn block_waiting(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    expected_head: &str,
    reason: &'static str,
    timer: Option<&ClaimedTimer>,
) -> Result<()> {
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
    } else if let Some(t) = timer {
        let _ = TimerStore::cancel_by_id(&mut tx, &t.id).await?;
    }
    tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    transaction::recycle(conn);
    if still_waiting {
        if let Ok(snapshot) = read::read(tasks, scope, task_id).await {
            tasks
                .publish_changed(scope, task_id, snapshot.resource_version)
                .await;
        }
        let (event, durable_task_id, state) = (
            "dt_transition",
            task_id.as_str(),
            DurableTaskState::Blocked.as_str(),
        );
        tracing::info!(event, durable_task_id, state, reason);
    }
    Ok(())
}

async fn wake_moved_head(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
    timer: Option<&ClaimedTimer>,
) -> Result<()> {
    let delivery = format!("head_moved:{}", moved.head);
    let continuation = Continuation::read_next(tasks, scope, task_id, CONTEXT_RECHECK)
        .await?
        .woken_by(task_id, &delivery);
    let prepared = tasks.turns.prepare(continuation.turn()).await?;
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
        if let Some(t) = timer {
            let _ = TimerStore::cancel_by_id(&mut tx, &t.id).await?;
        }
        tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(());
    };
    stage_moved_head(&mut tx, tasks, task_id, target, moved, prepared).await?;
    tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    transaction::recycle(conn);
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
    Ok(())
}

async fn stage_moved_head(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
    prepared: afd_turns::PreparedTurn<'_>,
) -> Result<()> {
    let _ = head::advance_on(&mut *tx, task_id, &target.head, moved).await?;
    super::super::continuation::retire(&mut *tx, task_id).await?;
    TimerStore::cancel_for_task_by_type(&mut *tx, task_id, TimerType::WaitRecheck).await?;
    let admitted = tasks
        .turns
        .stage_for_lane(&mut *tx, prepared, task_id)
        .await?;
    if !admitted.replayed {
        sqlx::query(sql::BIND_TURN)
            .bind(task_id)
            .bind(&admitted.stored.id)
            .bind(af_core::lane::lane_type::TASK)
            .bind(af_core::lane::status::IDLE)
            .execute(&mut **tx)
            .await
            .map_err(query(CONTEXT_RECHECK))?;
    }
    Ok(())
}

async fn cancel_timer_once(tasks: &DurableTasks, timer_id: &Uuid7) -> Result<()> {
    let mut conn = tasks.runs.pool().acquire().await?;
    let _ = TimerStore::cancel_by_id(&mut conn, timer_id).await?;
    Ok(())
}
