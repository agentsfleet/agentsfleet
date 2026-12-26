//! Live pull-request head refresh for ready tasks and moved-head target updates.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use sqlx::{PgConnection, types::Json};

use super::{
    DurableTaskRefusal, DurableTaskScope, DurableTasks,
    github::{BoundPr, LiveHead, StoredTarget},
    read, sql,
    stop_report::StopReport,
    transaction,
};
use crate::{Result, error::query};

/// Outcome of checking a ready pull-request task's live head before run issuance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadRefresh {
    /// Head is current, updated to the live commit, or the task has no pull request.
    Proceed,
    /// GitHub was unreachable; leave the task ready with its stored head unchanged.
    Unavailable,
    /// GitHub no longer shows the pull request; the task is blocked, and its person told.
    Blocked,
}

/// What a person reads when GitHub no longer shows a task's pull request.
const GONE: &str = "Work is blocked because GitHub no longer shows this repository or pull request. Check that both still exist and that the agentsfleet GitHub App can read the repository, then resume the task.";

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
) -> Result<HeadRefresh> {
    let Some(github) = tasks.dependencies.github.as_ref() else {
        return Ok(HeadRefresh::Proceed);
    };
    let Some(target) = ready_pr_target(tasks, scope, durable_task_id).await? else {
        return Ok(HeadRefresh::Proceed);
    };
    let session = match github.read_session_for_scope(scope).await {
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
        Err(fault) if is_gone(&fault) => {
            block_gone(tasks, scope, durable_task_id).await?;
            return Ok(HeadRefresh::Blocked);
        }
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

pub(super) async fn ready_pr_target(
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

/// A `ready` task's row, held until its transaction ends.
#[derive(sqlx::FromRow)]
pub(super) struct Ready {
    state: String,
    pub(super) generation: i64,
    resource_version: i64,
}

/// Locks the task under its fleet and thread; `None` when it is not `ready`.
pub(super) async fn lock_ready(
    connection: &mut PgConnection,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    context: &'static str,
) -> Result<Option<Ready>> {
    let _parent: Option<Uuid7> = sqlx::query_scalar(sql::LOCK_SCOPE)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(context))?;
    sqlx::query(sql::LOCK_SCOPE_THREAD)
        .bind(&scope.fleet_id)
        .execute(&mut *connection)
        .await
        .map_err(query(context))?;
    let locked: Option<Ready> = sqlx::query_as(sql::LOCK_DURABLE_TASK)
        .bind(durable_task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(connection)
        .await
        .map_err(query(context))?;
    Ok(locked.filter(|row| row.state == DurableTaskState::Ready.as_str()))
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
    let ready = lock_ready(&mut tx, scope, durable_task_id, "lock ready task").await?;
    let changed = if ready.is_some() {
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

/// Whether GitHub answered that the pull request is not there to read: gone,
/// withheld, or not shown to this installation. An outage or a rate limit says
/// none of these.
const fn is_gone(fault: &crate::Error) -> bool {
    matches!(
        fault.kind(),
        crate::error::ErrorKind::DurableTaskRemoteStatus {
            status: 404 | 410 | 451
        }
    )
}

/// Blocks a ready task whose pull request cannot be read any more, and reports
/// it to the conversation that started the task.
async fn block_gone(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
) -> Result<()> {
    const CONTEXT: &str = "block task whose pull request is gone";
    let state = DurableTaskState::Blocked.as_str();
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let Some(ready) = lock_ready(&mut tx, scope, durable_task_id, CONTEXT).await? else {
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(());
    };
    let (_id, reply_provider, reply_address): (Uuid7, Option<String>, Option<String>) =
        sqlx::query_as(sql::CONTROL)
            .bind(durable_task_id)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .bind(state)
            .bind(1_i64)
            .bind(false)
            .bind(ready.resource_version)
            .fetch_one(&mut *tx)
            .await
            .map_err(query(CONTEXT))?;
    super::continuation::retire(&mut tx, durable_task_id).await?;
    let snapshot = read::on(&mut tx, scope, durable_task_id).await?;
    let report = StopReport {
        scope: scope.clone(),
        durable_task_id: durable_task_id.clone(),
        title: snapshot.context.title.to_string(),
        generation: snapshot.context.generation,
        state,
        reason: Some("target_gone".to_owned()),
        summary: Some(GONE.to_owned()),
        reply_provider,
        reply_address,
    };
    let inserted = report.stage(&tasks.turns, &mut tx).await?;
    tx.commit().await.map_err(query(CONTEXT))?;
    transaction::recycle(connection);
    report.confirm(&tasks.turns, inserted).await;
    tasks
        .publish_changed(scope, durable_task_id, snapshot.resource_version)
        .await;
    let (event, reason) = ("dt_transition", "target_gone");
    tracing::info!(event, %durable_task_id, state, reason);
    Ok(())
}

fn log_unavailable(durable_task_id: &Uuid7, fault: &crate::Error) {
    let (event, durable_task_id, error_code) = (
        "dt_head_refresh_unavailable",
        durable_task_id.as_str(),
        fault.code(),
    );
    tracing::warn!(event, durable_task_id, %error_code);
}
