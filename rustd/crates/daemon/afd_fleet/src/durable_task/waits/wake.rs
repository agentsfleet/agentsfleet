//! A finished check on the exact head a task waits on wakes it, the way an
//! accepted input does: the wait is cancelled and the next attempt queued.
//! A task that published hears its head's checks while it is blocked, too.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use sqlx::PgConnection;

use super::super::{
    DurableTaskScope, DurableTasks, continuation::Continuation, github::BoundPr, guard, row, sql,
    transaction,
};
use crate::error::{Result, query};

const CONTEXT: &str = "wake durable task on check result";

/// The states whose armed wait a check wakes.
const HEARING: [&str; 2] = [
    DurableTaskState::Waiting.as_str(),
    DurableTaskState::Blocked.as_str(),
];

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

/// Wakes every task waiting on `check`'s head, answering how many woke.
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
        tasks.times().read_timeout,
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
/// after its wait was armed found the checks finished. That read is the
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
    };
    wake(tasks, scope, id, &check).await
}

/// Wakes one task, or answers `false` when its wait moved, it left the states
/// that hear it, its allowance is spent, or this delivery already woke it.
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
    let Some(woken) = transition(&mut transaction, scope, id, check, &continuation).await? else {
        transaction.rollback().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(false);
    };
    super::super::continuation::retire(&mut transaction, id).await?;
    let admitted = tasks.turns.stage(&mut transaction, prepared).await?;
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

/// Locks the task and moves it from its wait on `check`'s head to ready at
/// the continuation's generation, or answers `None` when it cannot.
async fn transition(
    connection: &mut PgConnection,
    scope: &DurableTaskScope,
    id: &Uuid7,
    check: &DurableTaskCheck<'_>,
    continuation: &Continuation,
) -> Result<Option<Woken>> {
    let locked: Option<Locked> = sqlx::query_as(sql::LOCK_DURABLE_TASK)
        .bind(id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(CONTEXT))?;
    let Some(locked) = locked else {
        return Ok(None);
    };
    let current = row::counter(locked.generation, "generation")?;
    if !HEARING.contains(&row::state(&locked.state)?.as_str())
        || current.checked_add(1) != Some(continuation.generation())
    {
        return Ok(None);
    }
    if !locked.can_resume {
        let (event, durable_task_id) = ("dt_check_wake_exhausted", id.as_str());
        tracing::info!(event, durable_task_id);
        return Ok(None);
    }
    sqlx::query_as(include_str!("sql/wake.sql"))
        .bind(id)
        .bind(check.head)
        .bind(DurableTaskState::Ready.as_str())
        .bind(HEARING.as_slice())
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))
}
