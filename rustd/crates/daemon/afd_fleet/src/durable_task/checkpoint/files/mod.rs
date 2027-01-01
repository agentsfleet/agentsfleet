//! Read-only paginated inspection and verified streaming download of workspace
//! files from a durable task's latest committed checkpoint.
//!
//! Private conversation `history_objects` are never returned or authorized.

mod manifest;
mod open;
mod stream;

use std::ops::Bound;

use af_chunk_store::Resolved;
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CHECKPOINT_FORMAT, CheckpointMode, DurableTaskFileEntry, DurableTaskFilesResponse,
};
use sqlx::PgConnection;

pub(in crate::durable_task) use self::manifest::ManifestCache;
pub use self::stream::CheckpointFileReader;
use super::row::Plan;
use crate::{
    Result,
    durable_task::{
        DurableTaskFuture as Reply, DurableTaskOperation, DurableTaskRefusal, DurableTaskRun,
        DurableTaskScope, DurableTasks, guard as durable_task_guard, observe, transaction,
    },
    error::query,
};

/// Authority calling a read-only checkpoint file listing or download.
#[derive(Debug, Clone, Copy)]
pub enum CheckpointFileCaller<'a> {
    /// Authenticated tenant-plane workspace/fleet scope.
    Scope(&'a DurableTaskScope),
    /// Active fenced runner on the same fleet.
    Run(DurableTaskRun<'a>),
}

/// Lists one sorted page of workspace entries from `durable_task_id`'s latest
/// committed checkpoint under `caller`.
pub(in crate::durable_task) fn trace_list_files<'a>(
    tasks: &'a DurableTasks,
    caller: CheckpointFileCaller<'a>,
    durable_task_id: &'a Uuid7,
    starting_after: Option<&'a str>,
    limit: u32,
) -> Reply<'a, DurableTaskFilesResponse> {
    let span = match caller {
        CheckpointFileCaller::Scope(_) => tracing::info_span!(
            "task_checkpoint_files_list",
            durable_task_id = durable_task_id.as_str()
        ),
        CheckpointFileCaller::Run(run) => tracing::info_span!(
            "runner_task_checkpoint_files_list",
            run_id = run.run_id.as_str(),
            durable_task_id = durable_task_id.as_str()
        ),
    };
    observe::trace(
        DurableTaskOperation::CheckpointPage,
        list_files(tasks, caller, durable_task_id, starting_after, limit),
        span,
    )
}

/// Opens a verified streaming reader for one workspace file under `caller`.
pub(in crate::durable_task) fn trace_open_file<'a>(
    tasks: &'a DurableTasks,
    caller: CheckpointFileCaller<'a>,
    durable_task_id: &'a Uuid7,
    path: &'a str,
) -> Reply<'a, CheckpointFileReader> {
    let span = match caller {
        CheckpointFileCaller::Scope(_) => tracing::info_span!(
            "task_checkpoint_file_open",
            durable_task_id = durable_task_id.as_str()
        ),
        CheckpointFileCaller::Run(run) => tracing::info_span!(
            "runner_task_checkpoint_file_open",
            run_id = run.run_id.as_str(),
            durable_task_id = durable_task_id.as_str()
        ),
    };
    observe::trace(
        DurableTaskOperation::CheckpointTransfer,
        open::open_file(tasks, caller, durable_task_id, path),
        span,
    )
}

pub(super) async fn resolve_caller(
    connection: &mut PgConnection,
    caller: CheckpointFileCaller<'_>,
) -> Result<(Uuid7, Uuid7)> {
    match caller {
        CheckpointFileCaller::Scope(scope) => {
            Ok((scope.workspace_id.clone(), scope.fleet_id.clone()))
        }
        CheckpointFileCaller::Run(run) => {
            let current = durable_task_guard::replay_run(connection, run).await?;
            Ok((current.workspace_id, current.fleet_id))
        }
    }
}

async fn list_files(
    tasks: &DurableTasks,
    caller: CheckpointFileCaller<'_>,
    durable_task_id: &Uuid7,
    starting_after: Option<&str>,
    limit: u32,
) -> Result<DurableTaskFilesResponse> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let (workspace_id, fleet_id) = resolve_caller(&mut tx, caller).await?;
    let response = list_in_tx(
        tasks,
        &mut tx,
        &workspace_id,
        &fleet_id,
        durable_task_id,
        starting_after,
        limit,
    )
    .await?;
    tx.commit()
        .await
        .map_err(query("finish durable task checkpoint file listing"))?;
    transaction::recycle(connection);
    Ok(response)
}

pub(super) async fn resolve_head(
    connection: &mut PgConnection,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    durable_task_id: &Uuid7,
) -> Result<Option<Uuid7>> {
    sqlx::query_scalar::<_, Option<Uuid7>>(include_str!("../sql/task_checkpoint_head.sql"))
        .bind(durable_task_id)
        .bind(fleet_id)
        .bind(workspace_id)
        .fetch_optional(connection)
        .await
        .map_err(query("resolve durable task checkpoint head"))?
        .ok_or_else(|| DurableTaskRefusal::NotFound.into())
}

pub(super) async fn load_ready_plan(
    connection: &mut PgConnection,
    checkpoint_id: &Uuid7,
    durable_task_id: &Uuid7,
) -> Result<Plan> {
    let plan = Plan::load_shared(connection, checkpoint_id, durable_task_id).await?;
    if !plan.ready
        || plan.abandoned
        || plan.mode()? != CheckpointMode::Incremental
        || u32::try_from(plan.format_version).ok() != Some(CHECKPOINT_FORMAT)
    {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(plan)
}

async fn list_in_tx(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    durable_task_id: &Uuid7,
    starting_after: Option<&str>,
    limit: u32,
) -> Result<DurableTaskFilesResponse> {
    let unavailable = || DurableTaskFilesResponse {
        items: Vec::new(),
        total: None,
        next_cursor: None,
    };
    let Some(checkpoint_id) =
        resolve_head(connection, workspace_id, fleet_id, durable_task_id).await?
    else {
        return Ok(unavailable());
    };
    let Some(plan) =
        not_found_as_none(load_ready_plan(connection, &checkpoint_id, durable_task_id).await)?
    else {
        return Ok(unavailable());
    };
    let tree = manifest::resolve_cached(&tasks.manifest_cache, connection, &plan).await?;
    let (items, total, next_cursor) = paginate(&tree, starting_after, limit);
    Ok(DurableTaskFilesResponse {
        items,
        total: Some(total),
        next_cursor,
    })
}

pub(super) fn not_found_as_none<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.code() == af_core::error_code::DURABLE_TASK_NOT_FOUND => Ok(None),
        Err(error) => Err(error),
    }
}

fn paginate(
    tree: &Resolved,
    starting_after: Option<&str>,
    limit: u32,
) -> (Vec<DurableTaskFileEntry>, u64, Option<String>) {
    let entries = tree.entries();
    let total = u64::try_from(entries.len()).unwrap_or(u64::MAX);
    let cap = usize::try_from(limit).unwrap_or(usize::MAX).max(1);
    let mut after = starting_after
        .map_or_else(
            || entries.range::<str, _>(..),
            |cursor| entries.range::<str, _>((Bound::Excluded(cursor), Bound::Unbounded)),
        )
        .filter_map(|(_, entry)| manifest::entry_to_wire(entry));
    let items: Vec<DurableTaskFileEntry> = after.by_ref().take(cap).collect();
    let has_more = after.next().is_some();
    let next_cursor = has_more
        .then(|| items.last().map(|last| last.path().to_owned()))
        .flatten();
    (items, total, next_cursor)
}

#[cfg(test)]
mod tests;
