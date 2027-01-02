//! GitHub can take longer to answer than a wait lives. Capture the wait before
//! HTTP and match it again under the task lock before applying any observation.

use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskCheck;
use afd_cron::{ClaimedTimer, TimerOutcome, TimerStore, TimerType};
use serde_json::value::RawValue;
use sqlx::{PgConnection, types::Json};

use crate::error::{ErrorKind, Result, query};

use super::super::{
    DurableTaskRefusal, DurableTaskScope, DurableTasks,
    github::{BoundPr, Session, StoredTarget},
    guard, row, transaction,
};
use super::recheck_commit::{Wake, block_waiting, wake_rechecked};
use super::{recheck_prompt, wait_recheck_delay, wake::HEARING};

const CONTEXT_RECHECK: &str = "recheck durable task wait";

#[derive(sqlx::FromRow)]
struct RecheckRow {
    workspace_id: Uuid7,
    fleet_id: Uuid7,
    generation: i64,
    target: Json<StoredTarget>,
    sequence: i64,
    observed_checks: Option<Json<Box<RawValue>>>,
}

#[derive(sqlx::FromRow)]
pub(super) struct LockedWait {
    pub(super) resource_version: i64,
    pub(super) checks_current: bool,
}

#[derive(Debug)]
pub(super) struct ActiveWait {
    pub(super) scope: DurableTaskScope,
    pub(super) task_id: Uuid7,
    pub(super) target: BoundPr,
    pub(super) generation: i64,
    pub(super) sequence: i64,
    pub(super) observed_checks: Option<Json<Box<RawValue>>>,
}

impl ActiveWait {
    fn matches_timer(&self, timer: &ClaimedTimer) -> bool {
        timer.timer_type == TimerType::WaitRecheck
            && timer.workspace_id.as_ref() == Some(&self.scope.workspace_id)
            && timer.fleet_id.as_ref() == Some(&self.scope.fleet_id)
            && timer.durable_task_id.as_ref() == Some(&self.task_id)
            && timer.prompt == recheck_prompt(self.sequence)
    }

    pub(super) async fn lock_on(&self, conn: &mut PgConnection) -> Result<Option<LockedWait>> {
        guard::scope(conn, &self.scope).await?;
        sqlx::query_as(include_str!("sql/lock_live_wait.sql"))
            .bind(&self.task_id)
            .bind(&self.scope.fleet_id)
            .bind(&self.scope.workspace_id)
            .bind(Json(&self.target))
            .bind(self.generation)
            .bind(self.sequence)
            .bind(HEARING.as_slice())
            .bind(&self.observed_checks)
            .fetch_optional(conn)
            .await
            .map_err(query(CONTEXT_RECHECK))
    }

    pub(super) async fn update_checks_on(
        &self,
        conn: &mut PgConnection,
        checks: &[DurableTaskCheck],
    ) -> Result<()> {
        sqlx::query(include_str!("sql/update_checks.sql"))
            .bind(&self.task_id)
            .bind(&self.target.head)
            .bind(Json(checks))
            .execute(conn)
            .await
            .map_err(query(CONTEXT_RECHECK))?;
        Ok(())
    }
}

/// A sparse timer belongs to one arming, even if its task waits again at the same head.
pub(in crate::durable_task) async fn recheck_wait(
    tasks: &DurableTasks,
    timer: &ClaimedTimer,
) -> Result<TimerOutcome> {
    let Some(task_id) = timer.durable_task_id.as_ref() else {
        return cancel_timer_once(tasks, &timer.id).await;
    };
    let Some(github) = tasks.dependencies.github.as_ref() else {
        return Ok(TimerOutcome::Fired);
    };
    let Some(wait) = load_active_wait(tasks, task_id)
        .await?
        .filter(|wait| wait.matches_timer(timer))
    else {
        return cancel_timer_once(tasks, &timer.id).await;
    };
    let live = async {
        let session = github.read_session_for_scope(&wait.scope).await?;
        observe(tasks, &wait, &session, Some(timer)).await
    }
    .await;
    match live {
        Ok(outcome) => Ok(outcome),
        Err(fault) if is_invalid_target(&fault) => {
            block_waiting(tasks, &wait, "target_invalid").await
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

/// The immediate post-arm read uses the original report's scope, PR and generation.
pub(in crate::durable_task) async fn recheck_with_session(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    generation: u64,
    session: &Session<'_>,
    timer: Option<&ClaimedTimer>,
) -> Result<TimerOutcome> {
    let Some(wait) = load_active_wait(tasks, task_id).await? else {
        return Ok(TimerOutcome::CancelledRace);
    };
    if &wait.scope != scope
        || &wait.target != target
        || row::counter(wait.generation, "generation")? != generation
        || timer.is_some_and(|timer| !wait.matches_timer(timer))
    {
        return Ok(TimerOutcome::CancelledRace);
    }
    observe(tasks, &wait, session, timer).await
}

async fn observe(
    tasks: &DurableTasks,
    wait: &ActiveWait,
    session: &Session<'_>,
    timer: Option<&ClaimedTimer>,
) -> Result<TimerOutcome> {
    let snapshot = session.status(&wait.target).await?;
    if !snapshot.open {
        return block_waiting(tasks, wait, "pr_closed").await;
    }
    let checks = if snapshot.head == wait.target.head {
        if snapshot.wait_settled(&wait.target) {
            return wake_rechecked(tasks, wait, Wake::Settled(&snapshot.checks), timer).await;
        }
        Some(snapshot.checks.as_slice())
    } else {
        if let Some(live) = wait.target.live_head(session).await? {
            return wake_rechecked(tasks, wait, Wake::Moved(&live), timer).await;
        }
        // The head reverted between reads. Never copy the other head's checks.
        None
    };
    if !keep_waiting(tasks, wait, checks).await? {
        return Ok(TimerOutcome::CancelledRace);
    }
    Ok(reschedule(timer))
}

pub(super) fn reschedule(timer: Option<&ClaimedTimer>) -> TimerOutcome {
    timer.map_or(TimerOutcome::Fired, |t| {
        TimerOutcome::RescheduleAt(clock::after(
            clock::now(),
            wait_recheck_delay(t.fired_count),
        ))
    })
}

async fn keep_waiting(
    tasks: &DurableTasks,
    wait: &ActiveWait,
    checks: Option<&[DurableTaskCheck]>,
) -> Result<bool> {
    let mut conn = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut conn).await?;
    let current = wait.lock_on(&mut tx).await?;
    if current.as_ref().is_some_and(|row| row.checks_current)
        && let Some(checks) = checks
    {
        wait.update_checks_on(&mut tx, checks).await?;
    }
    tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    transaction::recycle(conn);
    Ok(current.is_some())
}

async fn load_active_wait(tasks: &DurableTasks, task_id: &Uuid7) -> Result<Option<ActiveWait>> {
    let mut conn = tasks.runs.pool().acquire().await?;
    let row: Option<RecheckRow> = sqlx::query_as(include_str!("sql/select_for_recheck.sql"))
        .bind(task_id)
        .bind(HEARING.as_slice())
        .fetch_optional(&mut *conn)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let StoredTarget::ExistingPr(target) = row.target.0 else {
        return Ok(None);
    };
    Ok(Some(ActiveWait {
        scope: DurableTaskScope {
            workspace_id: row.workspace_id,
            fleet_id: row.fleet_id,
        },
        task_id: task_id.clone(),
        generation: row.generation,
        sequence: row.sequence,
        observed_checks: row.observed_checks,
        target,
    }))
}

async fn cancel_timer_once(tasks: &DurableTasks, timer_id: &Uuid7) -> Result<TimerOutcome> {
    let mut conn = tasks.runs.pool().acquire().await?;
    let _ = TimerStore::cancel_by_id(&mut conn, timer_id).await?;
    Ok(TimerOutcome::CancelledRace)
}
