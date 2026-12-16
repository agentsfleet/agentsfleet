//! Out-of-transaction `wait_recheck` fallback and PR head-move / PR-close healing.
//!
//! Healthy GitHub webhook deliveries wake `Waiting` tasks and cancel their
//! `wait_recheck` timer before it ever fires (zero GitHub API calls). When a
//! webhook is dropped, `recheck_wait` heals the wait on a sparse backoff
//! (`60s -> 5m -> 15m -> 30m`) with zero database connection held during HTTP (`CNX`).

use af_core::{clock, id::Uuid7};
use afd_cron::{ClaimedTimer, TimerOutcome, TimerStore};
use sqlx::types::Json;

use crate::error::{ErrorKind, Result, query};
use crate::policy::approved::Approved;

use super::super::{
    DurableTaskRefusal, DurableTaskScope, DurableTasks,
    github::{BoundPr, LiveHead, StoredTarget, status::Snapshot},
    row,
};
use super::recheck_commit::{block_waiting, wake_moved_head};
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

    let live = async {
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
    .await;
    match live {
        Ok(outcome) => Ok(outcome),
        Err(fault) if is_invalid_target(&fault) => {
            block_waiting(tasks, &scope, task_id, &target.head, "target_invalid").await
        }
        Err(fault) => Err(fault),
    }
}

const fn is_invalid_target(fault: &crate::Error) -> bool {
    matches!(
        fault.kind(),
        ErrorKind::DurableTaskRefused {
            reason: DurableTaskRefusal::InvalidTarget
        }
    )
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
    session: &super::super::github::Session<'_>,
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
        return block_waiting(tasks, scope, task_id, &target.head, "pr_closed").await;
    }
    if snapshot.head != target.head {
        return match moved {
            Some(live) => wake_moved_head(tasks, scope, task_id, target, live).await,
            None => Ok(reschedule_or_fired(timer)),
        };
    }

    update_wait_checks(tasks, task_id, &target.head, &snapshot.checks).await?;
    if snapshot.wait_settled(target) {
        let woke = on_recheck(tasks, scope, task_id, target, generation).await?;
        if woke && let Some(t) = timer {
            cancel_timer_once(tasks, &t.id).await?;
        }
        return Ok(TimerOutcome::Fired);
    }

    if let Some(t) = timer
        && snapshot.checks.is_empty()
        && t.fired_count >= EMPTY_CHECKS_MAX_PROBES
    {
        return block_waiting(tasks, scope, task_id, &target.head, "no_checks").await;
    }
    Ok(reschedule_or_fired(timer))
}

fn reschedule_or_fired(timer: Option<&ClaimedTimer>) -> TimerOutcome {
    timer.map_or(TimerOutcome::Fired, |t| {
        TimerOutcome::RescheduleAt(clock::after(
            clock::now(),
            wait_recheck_delay(t.fired_count),
        ))
    })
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

async fn cancel_timer_once(tasks: &DurableTasks, timer_id: &Uuid7) -> Result<()> {
    let mut conn = tasks.runs.pool().acquire().await?;
    let _ = TimerStore::cancel_by_id(&mut conn, timer_id).await?;
    Ok(())
}
