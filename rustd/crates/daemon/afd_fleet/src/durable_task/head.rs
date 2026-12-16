//! Live pull-request head refresh for ready tasks and moved-head target updates.

use crate::policy::approved::Approved;
use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use sqlx::{PgConnection, types::Json};

use super::{
    DurableTaskRefusal, DurableTaskScope, DurableTasks,
    github::{BoundPr, LiveHead, StoredTarget},
    read, sql, transaction,
};
use crate::{Result, error::query};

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

pub(super) const fn is_target_refusal(fault: &crate::Error) -> bool {
    matches!(
        fault.kind(),
        crate::error::ErrorKind::DurableTaskRefused {
            reason: DurableTaskRefusal::InvalidTarget | DurableTaskRefusal::StaleState
        }
    )
}

fn log_unavailable(durable_task_id: &Uuid7, fault: &crate::Error) {
    let (event, durable_task_id, error_code) = (
        "dt_head_refresh_unavailable",
        durable_task_id.as_str(),
        fault.code(),
    );
    tracing::warn!(event, durable_task_id, %error_code);
}
