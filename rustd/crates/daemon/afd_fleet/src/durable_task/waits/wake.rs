//! Pull-request check wait aggregation and out-of-transaction `wait_recheck` (`M266_001` §4).
//!
//! Incoming provider check deliveries merge into `fleet.durable_tasks.wait_checks`:
//! a failing conclusion wakes the task immediately, while a passing check only wakes
//! once every tracked check on `wait_expected_head` has completed. Periodic
//! `wait_recheck` timers recover dropped webhooks by reading GitHub strictly outside
//! any PostgreSQL transaction (`CNX`).

use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskCheck as StoredCheck, DurableTaskState};
use afd_cron::{ClaimedTimer, TimerOutcome, TimerStore, TimerType};
use afd_gate::policy::approved::Approved;
use sqlx::{PgConnection, types::Json};

use super::super::{
    DurableTaskScope, DurableTasks,
    continuation::Continuation,
    github::{BoundPr, StoredTarget, status::is_failing_conclusion},
    guard, row, sql, transaction,
};
use crate::error::{Result, query};

const CONTEXT: &str = "wake durable task on check result";
const CONTEXT_RECHECK: &str = "recheck durable task wait";

/// The states whose armed wait a check wakes.
const HEARING: [&str; 2] = [
    DurableTaskState::Waiting.as_str(),
    DurableTaskState::Blocked.as_str(),
];

/// An individual finished check result reported by a webhook delivery (`M266_001` §4).
#[derive(Debug, Clone, Copy)]
pub struct DeliveredCheck<'a> {
    /// Provider check run or workflow run identifier (`0` when absent).
    pub id: u64,
    /// Human-readable check name.
    pub name: &'a str,
    /// Provider app slug (empty when absent).
    pub app: &'a str,
    /// Check status (typically `"completed"`).
    pub status: &'a str,
    /// Check conclusion (e.g. `"success"`, `"failure"`, `"timed_out"`).
    pub conclusion: Option<&'a str>,
}

impl DeliveredCheck<'_> {
    /// Whether this check finished with a failing conclusion that must wake immediately.
    #[must_use]
    pub fn is_failure(&self) -> bool {
        self.status == "completed" && is_failing_conclusion(self.conclusion)
    }
}

/// A finished check result, as a verified provider delivery reports it.
#[derive(Debug, Clone, Copy)]
pub struct DurableTaskCheck<'a> {
    /// The workspace the delivery's installation is connected to.
    pub workspace_id: &'a Uuid7,
    /// The provider installation the delivery was sent for.
    pub installation_id: u64,
    /// The provider's immutable repository identity.
    pub repository_id: u64,
    /// The commit the check ran on.
    pub head: &'a str,
    /// The delivery's replay key: a replay of it wakes nothing.
    pub delivery: &'a str,
    /// Optional individual check result to aggregate into `fleet.durable_tasks.wait_checks`.
    /// When `Some`, wakes immediately on failure or once all tracked checks complete.
    /// When `None`, wakes immediately (used by recheck or unscoped deliveries).
    pub check: Option<DeliveredCheck<'a>>,
}

#[derive(sqlx::FromRow)]
struct Waiting {
    id: Uuid7,
    fleet_id: Uuid7,
}

#[derive(sqlx::FromRow)]
struct Locked {
    state: String,
    generation: i64,
    can_resume: bool,
}

#[derive(sqlx::FromRow)]
struct Woken {
    generation: i64,
    resource_version: i64,
}

#[derive(sqlx::FromRow)]
struct RecheckRow {
    workspace_id: Uuid7,
    fleet_id: Uuid7,
    status: String,
    generation: i64,
    target: Json<StoredTarget>,
    wait_expected_head: Option<String>,
    wait_cancelled_at: Option<jiff_sqlx::Timestamp>,
    can_resume: bool,
}

/// Wakes every task waiting on `check`'s head that settles, answering how many woke.
pub(in crate::durable_task) async fn on_check(
    tasks: &DurableTasks,
    check: &DurableTaskCheck<'_>,
) -> Result<usize> {
    let waiting: Vec<Waiting> = super::super::fetch::rows(
        tasks.runs.pool(),
        sqlx::query_as(include_str!("sql/waiting_on_head.sql"))
            .bind(check.workspace_id)
            .bind(check.head)
            .bind(HEARING.as_slice())
            .bind(i64::try_from(check.repository_id).unwrap_or(i64::MAX))
            .bind(i64::try_from(check.installation_id).unwrap_or(i64::MAX)),
        CONTEXT,
    )
    .await?;
    let mut woken = 0;
    for task in waiting {
        let scope = DurableTaskScope {
            workspace_id: check.workspace_id.clone(),
            fleet_id: task.fleet_id,
        };
        if wake(tasks, &scope, &task.id, check).await? {
            woken += 1;
        }
    }
    Ok(woken)
}

/// Wakes `id`, waiting at `generation` on `target`'s head, when the read
/// after its wait was armed found the checks settled. That read is the
/// delivery: one per armed wait, so a second read wakes nothing.
pub(in crate::durable_task) async fn on_recheck(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    id: &Uuid7,
    target: &BoundPr,
    generation: u64,
) -> Result<bool> {
    let delivery = format!("recheck:{generation}");
    let check = DurableTaskCheck {
        workspace_id: &scope.workspace_id,
        installation_id: target.installation_id,
        repository_id: target.repository_id,
        head: &target.head,
        delivery: &delivery,
        check: None,
    };
    wake(tasks, scope, id, &check).await
}

/// Handles a claimed `wait_recheck` timer strictly out-of-transaction (`CNX`, `M266_001` §4):
/// 1. Short read acquires target & approved scope, then drops the DB connection.
/// 2. Calls GitHub HTTP with zero database connection held.
/// 3. Opens a second short transaction to wake (if settled), update checks, or clear the wait.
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

    // Phase 1: short read, release DB connection before any HTTP I/O (`CNX`).
    let loaded = {
        let mut conn = tasks.runs.pool().acquire().await?;
        let row: Option<RecheckRow> = sqlx::query_as(include_str!("sql/select_for_recheck.sql"))
            .bind(task_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(query(CONTEXT_RECHECK))?;
        let Some(row) = row else {
            let _ = TimerStore::cancel_by_id(&mut conn, &timer.id).await?;
            return Ok(TimerOutcome::CancelledRace);
        };
        let target = match row.target.0 {
            StoredTarget::ExistingPr(target) => target,
            StoredTarget::ApiOnly => {
                let _ = TimerStore::cancel_by_id(&mut conn, &timer.id).await?;
                return Ok(TimerOutcome::CancelledRace);
            }
        };
        let active = HEARING.contains(&row.status.as_str())
            && row.can_resume
            && row.wait_cancelled_at.is_none()
            && row.wait_expected_head.as_deref() == Some(target.head.as_str());
        if !active {
            let _ = TimerStore::cancel_by_id(&mut conn, &timer.id).await?;
            return Ok(TimerOutcome::CancelledRace);
        }
        let scope = DurableTaskScope {
            workspace_id: row.workspace_id,
            fleet_id: row.fleet_id,
        };
        let generation = row::counter(row.generation, "generation")?;
        let approved = Approved::read_on(&mut conn, &scope.fleet_id).await?;
        drop(conn);
        (scope, generation, target, approved)
    };

    let (scope, generation, target, approved) = loaded;

    // Phase 2: external GitHub API read with ZERO database connection held (`CNX`).
    let session = github
        .read_session_for_scope(&scope, &approved, &target.repository)
        .await?;
    let snapshot = session.status(&target).await?;

    // Phase 3: second short transaction to wake, update checks, or clear the wait.
    if !snapshot.open || snapshot.head != target.head {
        let mut conn = transaction::acquire(tasks.runs.pool()).await?;
        let mut tx = transaction::begin(&mut conn).await?;
        super::cancel(&mut tx, task_id).await?;
        let _ = TimerStore::cancel_by_id(&mut tx, &timer.id).await?;
        tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(TimerOutcome::Fired);
    }

    {
        let mut conn = tasks.runs.pool().acquire().await?;
        sqlx::query(include_str!("sql/update_checks.sql"))
            .bind(task_id)
            .bind(&target.head)
            .bind(Json(&snapshot.checks))
            .execute(&mut *conn)
            .await
            .map_err(query(CONTEXT_RECHECK))?
    };

    if snapshot.wait_settled(&target) {
        let woke = on_recheck(tasks, &scope, task_id, &target, generation).await?;
        if woke {
            cancel_timer_once(tasks, &timer.id).await?;
        }
    }
    Ok(TimerOutcome::Fired)
}

async fn cancel_timer_once(tasks: &DurableTasks, timer_id: &Uuid7) -> Result<()> {
    let mut conn = tasks.runs.pool().acquire().await?;
    let _ = TimerStore::cancel_by_id(&mut conn, timer_id).await?;
    Ok(())
}

/// Merges `delivered` into `checks` in-place (by non-zero id, else by name) and returns
/// whether the aggregated wait should wake immediately.
pub(super) fn merge_check(checks: &mut Vec<StoredCheck>, delivered: DeliveredCheck<'_>) -> bool {
    let matched = checks.iter_mut().find(|existing| {
        (delivered.id != 0 && existing.id == delivered.id)
            || (!delivered.name.is_empty() && existing.name == delivered.name)
    });
    if let Some(existing) = matched {
        if delivered.id != 0 {
            existing.id = delivered.id;
        }
        if !delivered.app.is_empty() {
            delivered.app.clone_into(&mut existing.app);
        }
        delivered.status.clone_into(&mut existing.status);
        existing.conclusion = delivered.conclusion.map(str::to_owned);
    } else {
        checks.push(StoredCheck {
            id: delivered.id,
            name: delivered.name.to_owned(),
            app: delivered.app.to_owned(),
            status: delivered.status.to_owned(),
            conclusion: delivered.conclusion.map(str::to_owned),
        });
    }
    delivered.is_failure() || (!checks.is_empty() && checks.iter().all(|c| c.status == "completed"))
}

/// Wakes one task, or answers `false` when its wait moved, it left the states
/// that hear it, its allowance is spent, partial passing checks are still in progress,
/// or this delivery already woke it.
async fn wake(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    id: &Uuid7,
    check: &DurableTaskCheck<'_>,
) -> Result<bool> {
    let continuation = Continuation::read_next(tasks, scope, id, CONTEXT)
        .await?
        .woken_by(id, check.delivery);
    let prepared = tasks.turns.prepare(continuation.turn()).await?;
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut transaction = transaction::begin(&mut connection).await?;
    guard::scope(&mut transaction, scope).await?;
    let Outcome::Woke(woken) =
        transition(&mut transaction, scope, id, check, &continuation).await?
    else {
        // When `check.check` updated `wait_checks` without waking, commit that update;
        // otherwise rollback leaves no trace.
        if check.check.is_some() {
            transaction.commit().await.map_err(query(CONTEXT))?;
        } else {
            transaction.rollback().await.map_err(query(CONTEXT))?;
        }
        transaction::recycle(connection);
        return Ok(false);
    };
    super::super::continuation::retire(&mut transaction, id).await?;
    TimerStore::cancel_for_task_by_type(&mut transaction, id, TimerType::WaitRecheck).await?;
    let admitted = tasks
        .turns
        .stage_for_lane(&mut transaction, prepared, id)
        .await?;
    if admitted.replayed {
        // This delivery woke the task once already: roll the wake back and
        // hand the healthy connection back to the pool.
        transaction.rollback().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(false);
    }
    sqlx::query(sql::BIND_TURN)
        .bind(id)
        .bind(&admitted.stored.id)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::IDLE)
        .execute(&mut *transaction)
        .await
        .map_err(query(CONTEXT))?;
    transaction.commit().await.map_err(query(CONTEXT))?;
    transaction::recycle(connection);
    let version = row::counter(woken.resource_version, "resource version")?;
    tasks.publish_changed(scope, id, version).await;
    continuation.confirm(tasks).await;
    let (event, reason) = ("dt_transition", "check_result");
    let (durable_task_id, generation) = (id.as_str(), woken.generation);
    let state = DurableTaskState::Ready.as_str();
    tracing::info!(event, durable_task_id, generation, state, reason);
    Ok(true)
}

enum Outcome {
    Woke(Woken),
    StillWaiting,
}

/// Locks the task, optionally aggregates the delivered check into `wait_checks`,
/// and moves it from its wait on `check`'s head to ready at the continuation's
/// generation, or answers [`Outcome::StillWaiting`] when it cannot or should not wake yet.
async fn transition(
    connection: &mut PgConnection,
    scope: &DurableTaskScope,
    id: &Uuid7,
    check: &DurableTaskCheck<'_>,
    continuation: &Continuation,
) -> Result<Outcome> {
    let locked: Option<Locked> = sqlx::query_as(sql::LOCK_DURABLE_TASK)
        .bind(id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(CONTEXT))?;
    let Some(locked) = locked else {
        return Ok(Outcome::StillWaiting);
    };
    let current = row::counter(locked.generation, "generation")?;
    if !HEARING.contains(&row::state(&locked.state)?.as_str())
        || current.checked_add(1) != Some(continuation.generation())
    {
        return Ok(Outcome::StillWaiting);
    }
    if let Some(delivered) = check.check {
        let existing: Option<Option<Json<Vec<StoredCheck>>>> = sqlx::query_scalar(
            "SELECT wait_checks FROM fleet.durable_tasks \
             WHERE id = $1 AND wait_expected_head = $2 \
               AND wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL",
        )
        .bind(id)
        .bind(check.head)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(CONTEXT))?;
        let Some(existing) = existing else {
            return Ok(Outcome::StillWaiting);
        };
        let mut checks = existing.map_or_default(|j| j.0);
        let should_wake = merge_check(&mut checks, delivered);
        sqlx::query(include_str!("sql/update_checks.sql"))
            .bind(id)
            .bind(check.head)
            .bind(Json(&checks))
            .execute(&mut *connection)
            .await
            .map_err(query(CONTEXT))?;
        if !should_wake {
            return Ok(Outcome::StillWaiting);
        }
    }
    if !locked.can_resume {
        let (event, durable_task_id) = ("dt_check_wake_exhausted", id.as_str());
        tracing::info!(event, durable_task_id);
        return Ok(Outcome::StillWaiting);
    }
    let woken = sqlx::query_as(include_str!("sql/wake.sql"))
        .bind(id)
        .bind(check.head)
        .bind(DurableTaskState::Ready.as_str())
        .bind(HEARING.as_slice())
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))?;
    Ok(woken.map_or(Outcome::StillWaiting, Outcome::Woke))
}
