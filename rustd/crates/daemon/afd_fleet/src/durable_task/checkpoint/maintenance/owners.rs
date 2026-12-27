//! Private owner deletion takes the same task lock as capture and restore pins.

use crate::{
    Result,
    durable_task::{DurableTaskScope, DurableTasks, guard as durable_task_guard, sql, transaction},
    error::query,
};
use af_core::id::Uuid7;
use jiff_sqlx::ToSqlx as _;
use std::collections::BTreeMap;

#[derive(sqlx::FromRow)]
struct DurableTask {
    id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checkpoint_cleanup_at: jiff::Timestamp,
}

pub(super) async fn retain(
    tasks: &DurableTasks,
    cursor: &mut crate::durable_task::CheckpointMaintenanceCursor,
) -> Result<(u64, u64)> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let cutoff = if let Some(existing) = cursor.cutoff {
        existing
    } else {
        let db_now: jiff_sqlx::Timestamp =
            sqlx::query_scalar(include_str!("../sql/statement_clock.sql"))
                .fetch_one(&mut **connection)
                .await
                .map_err(query("read database clock for checkpoint retention"))?;
        let ts = db_now.to_jiff();
        cursor.cutoff = Some(ts);
        ts
    };
    let rows: Vec<DurableTask> = sqlx::query_as(include_str!("../sql/retention_durable_tasks.sql"))
        .bind(cutoff.to_sqlx())
        .bind(cursor.after.as_ref().map(|(at, _id)| at.to_sqlx()))
        .bind(cursor.after.as_ref().map(|(_at, id)| id))
        .bind(tasks.times().gc_batch())
        .fetch_all(&mut **connection)
        .await
        .map_err(query("read indexed due checkpoint owners"))?;
    transaction::recycle(connection);
    if rows.is_empty() {
        cursor.after = None;
        cursor.cutoff = None;
        return Ok((0, 0));
    }
    let (mut removed, mut deferred) = (0, 0);
    for task in rows {
        // Advance before awaiting; a cancelled or contended item cannot starve later owners.
        cursor.after = Some((task.checkpoint_cleanup_at, task.id.clone()));
        match retain_one(tasks, &task).await {
            Ok(count) => removed += count,
            Err(error) => {
                deferred += 1;
                tracing::warn!(event = "dt_checkpoint_retention_deferred", durable_task_id = %task.id, error_code = %error.code());
            }
        }
    }
    Ok((removed, deferred))
}

async fn retain_one(tasks: &DurableTasks, task: &DurableTask) -> Result<u64> {
    let scope = DurableTaskScope {
        fleet_id: task.fleet_id.clone(),
        workspace_id: task.workspace_id.clone(),
    };
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    durable_task_guard::scope(&mut tx, &scope).await?;
    let locked: Option<String> = sqlx::query_scalar(sql::LOCK_DURABLE_TASK)
        .bind(&task.id)
        .bind(&task.fleet_id)
        .bind(&task.workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(query(
            "serialize checkpoint retention with current task state",
        ))?;
    let removed = if locked.is_some() {
        sqlx::query(include_str!("../sql/retention_abandon.sql"))
            .bind(&task.id)
            .bind(crate::run::sql::RUN_STATUS_ACTIVE)
            .execute(&mut *tx)
            .await
            .map_err(query("abandon expired or fenced capture owners"))?;
        // Evaluate retention delete and next cleanup deadline against one post-lock instant
        // so pins/grace deadlines expiring between statements cannot clear `checkpoint_cleanup_at`.
        let checked_at: jiff_sqlx::Timestamp =
            sqlx::query_scalar(include_str!("../sql/statement_clock.sql"))
                .fetch_one(&mut *tx)
                .await
                .map_err(query("read post-lock retention clock"))?;
        let removed = sqlx::query(include_str!("../sql/retention_delete.sql"))
            .bind(&task.id)
            .bind(tasks.times().live_generations())
            .bind(tasks.times().terminal_seconds())
            .bind(checked_at)
            .execute(&mut *tx)
            .await
            .map_err(query(
                "remove obsolete private generations while preserving current pins",
            ))?
            .rows_affected();
        let scope = super::super::receipt_scope(&task.workspace_id, &task.id);
        sqlx::query(include_str!("../sql/retention_next.sql"))
            .bind(&task.id)
            .bind(tasks.times().terminal_seconds())
            .bind(&scope)
            .bind(checked_at)
            .execute(&mut *tx)
            .await
            .map_err(query(
                "schedule only the next actual checkpoint retention deadline",
            ))?;
        removed
    } else {
        0
    };
    tx.commit()
        .await
        .map_err(query("commit private checkpoint owner retention"))?;
    transaction::recycle(connection);
    Ok(removed)
}

#[derive(sqlx::FromRow)]
struct Base {
    id: Uuid7,
    workspace_id: Uuid7,
}

pub(super) async fn bases(tasks: &DurableTasks) -> Result<u64> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let bases: Vec<Base> = sqlx::query_as(include_str!("../sql/base_orphans.sql"))
        .bind(tasks.times().orphan_seconds())
        .bind(tasks.times().gc_batch())
        .fetch_all(&mut **connection)
        .await
        .map_err(query("read retained bases without checkpoint owners"))?;
    transaction::recycle(connection);
    let mut workspaces: BTreeMap<Uuid7, Vec<Uuid7>> = BTreeMap::new();
    for base in bases {
        workspaces
            .entry(base.workspace_id)
            .or_default()
            .push(base.id);
    }
    let mut removed = 0;
    // Each workspace batch holds one workspace+storage lock; no task lock follows it.
    for (workspace, ids) in workspaces {
        removed += erase_bases(tasks, &workspace, &ids).await?;
    }
    Ok(removed)
}

async fn erase_bases(tasks: &DurableTasks, workspace: &Uuid7, ids: &[Uuid7]) -> Result<u64> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let removed = if super::lock(&mut tx, workspace).await? {
        sqlx::query(include_str!("../sql/base_delete.sql"))
            .bind(ids)
            .bind(workspace)
            .bind(tasks.times().orphan_seconds())
            .execute(&mut *tx)
            .await
            .map_err(query("remove only still-unreferenced retained bases"))?
            .rows_affected()
    } else {
        0
    };
    tx.commit()
        .await
        .map_err(query("commit unreferenced base retention"))?;
    transaction::recycle(connection);
    Ok(removed)
}
