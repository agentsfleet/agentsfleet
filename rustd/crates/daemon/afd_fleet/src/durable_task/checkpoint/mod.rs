//! Fenced plans, immutable object custody and bounded recovery on existing runs.

mod base;
pub(crate) mod chain;
mod commit;
mod custody;
mod effective;
mod files;
mod guard;
mod maintenance;
mod manifest;
mod object_row;
mod objects;
mod page;
mod pins;
mod plan;
mod plan_replay;
mod retire;
mod row;
pub(crate) mod sandbox;
mod tier_bytes;
mod transfer;

pub(super) use commit::publish;
pub(crate) use custody::{
    CiphertextDescriptor, accept, allocate_objects, freeze_and_protect, protect_objects, supersede,
    write_page,
};
pub use files::{CheckpointFileCaller, CheckpointFileReader};
pub(in crate::durable_task) use files::{ManifestCache, trace_list_files, trace_open_file};
pub use maintenance::CHECKPOINT_MAINTENANCE_PERIOD;
pub(crate) use maintenance::wake_maintenance;
pub(super) use maintenance::{maintain, next_due_delay};
pub(crate) use object_row::Object as StoredObject;
pub(super) use objects::register;
pub(super) use page::{read, write};
pub(super) use pins::{release, renew};
pub(super) use plan::create;
pub(crate) use retire::{retire, rotate};
pub(super) use transfer::{authorize, list, uploads};

use crate::{
    Result,
    durable_task::{
        CheckpointMaintenance, CheckpointMaintenanceCursor, DurableTaskFuture as Reply,
        DurableTaskRun, DurableTasks, observe,
    },
    error::query,
};
use af_core::id::Uuid7;
use af_observability::metrics::label::durable_task::DurableTaskOperation;
use af_wire::durable_task as wire;
use garde::Valid;
use std::time::Duration;

pub(in crate::durable_task) fn trace_maintain<'a>(
    tasks: &'a DurableTasks,
    cursor: &'a mut CheckpointMaintenanceCursor,
) -> Reply<'a, CheckpointMaintenance> {
    observe::trace(
        DurableTaskOperation::CheckpointSweep,
        maintain(tasks, cursor),
        tracing::info_span!("checkpoint_maintenance"),
    )
}

pub(in crate::durable_task) fn trace_plan<'a>(
    tasks: &'a DurableTasks,
    run: DurableTaskRun<'a>,
    input: &'a Valid<wire::CheckpointPlanInput>,
) -> Reply<'a, wire::CheckpointPlan> {
    observe::trace(
        DurableTaskOperation::CheckpointPlan,
        create(tasks, run, input),
        tracing::info_span!("plan_checkpoint", run_id = run.run_id.as_str()),
    )
}

pub(in crate::durable_task) fn trace_write<'a>(
    tasks: &'a DurableTasks,
    run: DurableTaskRun<'a>,
    checkpoint: &'a Uuid7,
    page: &'a Uuid7,
    input: &'a Valid<wire::CheckpointPageInput>,
) -> Reply<'a, wire::CheckpointPage> {
    observe::trace(
        DurableTaskOperation::CheckpointPage,
        write(tasks, run, checkpoint, page, input),
        tracing::info_span!("write_checkpoint_page", run_id = run.run_id.as_str()),
    )
}

pub(in crate::durable_task) fn trace_publish<'a>(
    tasks: &'a DurableTasks,
    run: DurableTaskRun<'a>,
    checkpoint: &'a Uuid7,
    input: &'a Valid<wire::CheckpointCommitInput>,
) -> Reply<'a, wire::CheckpointPlan> {
    observe::trace(
        DurableTaskOperation::CheckpointCommit,
        publish(tasks, run, checkpoint, input),
        tracing::info_span!("commit_checkpoint", run_id = run.run_id.as_str()),
    )
}

/// Serializes workspace-wide checkpoint maintenance and key rotation until the transaction ends.
pub(crate) async fn lock_storage(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
) -> Result<()> {
    sqlx::query_scalar::<_, Uuid7>(include_str!("sql/lock_storage.sql"))
        .bind(workspace)
        .fetch_one(connection)
        .await
        .map_err(query("lock workspace checkpoint storage"))?;
    Ok(())
}

/// Acquires the shared workspace checkpoint lock plus an exclusive per-lane (or
/// per-repository) lock so different fleets commit checkpoints concurrently while
/// still strictly serializing against workspace key rotation and orphan GC.
pub(crate) async fn lock_thread_storage(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    scope_key: &str,
) -> Result<()> {
    sqlx::query_scalar::<_, Uuid7>(include_str!("sql/lock_thread_storage.sql"))
        .bind(workspace)
        .bind(scope_key)
        .fetch_one(connection)
        .await
        .map_err(query("lock lane checkpoint storage"))?;
    Ok(())
}

/// The `loops.replay_receipts` scope of a task's checkpoint allocations: one
/// retry key per operation for as long as the receipt stays.
pub(super) fn receipt_scope(workspace: &Uuid7, task: &Uuid7) -> String {
    format!("{workspace}:durable_task:{task}:checkpoint")
}

/// How long a checkpoint's uploads or restore may run in total, by default.
// limit: FS11
pub(crate) const TRANSFER: Duration = Duration::from_mins(15);
/// How long a restoring checkpoint is pinned, by default.
// limit: FS13
pub(crate) const PIN: Duration = Duration::from_mins(30);
/// How long a runner's presigned upload or download link stays valid, by default.
// limit: FS12
pub(crate) const LINK: Duration = Duration::from_mins(5);
/// How long an uncommitted upload is kept, by default.
// limit: FS13
pub(crate) const ORPHAN: Duration = Duration::from_hours(1);
/// Objects deleted per storage call, by default.
// limit: FS16
pub(crate) const GC_BATCH: u32 = 256;
/// Newest checkpoints kept per task, by default.
// limit: FS10
pub(crate) const LIVE_GENERATIONS: u32 = 3;
/// How long a finished task's records are kept, by default.
// limit: FS10
pub(crate) const TERMINAL: Duration = af_core::timing::DAY.saturating_mul(14);
