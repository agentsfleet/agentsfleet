//! Accepted uploads and complete pages precede the single recovery-pointer transition.

use super::{
    guard,
    row::{Pin, Plan},
};
use crate::run::save_ceilings::Saver;
use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal, DurableTaskRun, DurableTasks, execution, guard as durable_task_guard,
        row::{counter, sql_counter},
        transaction,
    },
    error::query,
};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointCommitInput, CheckpointMode, CheckpointPlan, CheckpointTransferPurpose,
};
use afd_turns::view::activity::Announcement;
use sqlx::PgConnection;

use super::manifest::verify_manifest;

pub(in crate::durable_task) async fn publish(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    checkpoint: &Uuid7,
    input: &garde::Valid<CheckpointCommitInput>,
) -> Result<CheckpointPlan> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let current = durable_task_guard::run(&mut tx, run).await?;
    let task = current
        .durable_task_id
        .clone()
        .filter(|task| *task == input.durable_task.durable_task_id)
        .ok_or(DurableTaskRefusal::NotFound)?;
    let previous = Plan::load(&mut tx, checkpoint, &task).await?;
    if previous.ready {
        let response = replayed(&mut tx, &previous, checkpoint, input).await?;
        tx.commit()
            .await
            .map_err(query("read committed checkpoint replay"))?;
        transaction::recycle(connection);
        return Ok(response);
    }
    let (owned, plan, response, told, waiting) =
        finalize_plan(tasks, &mut tx, run, current, previous, input).await?;
    tx.commit()
        .await
        .map_err(query("commit saved generation and durable references"))?;
    transaction::recycle(connection);
    notify_published(tasks, &owned, &plan, told, waiting).await?;
    Ok(response)
}

async fn finalize_plan(
    tasks: &DurableTasks,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: DurableTaskRun<'_>,
    current: durable_task_guard::RunRow,
    previous: Plan,
    input: &garde::Valid<CheckpointCommitInput>,
) -> Result<(
    execution::Owned,
    Plan,
    CheckpointPlan,
    Announcement,
    Vec<Uuid7>,
)> {
    let owned = execution::on_current(tx, current, &input.durable_task).await?;
    let pin_id = durable_task_guard::id(&input.pin_id, "pin_id")?;
    let (owned, plan, pin) = guard::with_execution_plan(
        tx,
        run,
        owned,
        previous,
        &pin_id,
        CheckpointTransferPurpose::Upload,
    )
    .await?;
    let plan = mark_ready(tx, &owned, plan, &pin, input, tasks.times().build_cache).await?;
    let response = plan.wire(&pin, false)?;
    let told = resumed(tx, &owned, &plan).await?;
    let waiting = base_waiters(tx, &plan).await?;
    Ok((owned, plan, response, told, waiting))
}

async fn notify_published(
    tasks: &DurableTasks,
    owned: &execution::Owned,
    plan: &Plan,
    told: Announcement,
    waiting: Vec<Uuid7>,
) -> Result<()> {
    told.announce_on(&tasks.runs.streams()).await;
    super::wake_maintenance(&tasks.runs.streams()).await;
    wake(tasks, waiting).await;
    if plan.mode()? == CheckpointMode::Incremental {
        let version = owned.snapshot.resource_version.saturating_add(1);
        tasks
            .publish_changed(&owned.scope, &plan.durable_task_id, version)
            .await;
    }
    Ok(())
}

/// A generation already published answers a replay of its own commit, and
/// refuses one that names other contents or cursors.
async fn replayed(
    connection: &mut PgConnection,
    previous: &Plan,
    checkpoint: &Uuid7,
    input: &CheckpointCommitInput,
) -> Result<CheckpointPlan> {
    if previous.manifest_root.as_deref() != Some(input.manifest_root.as_str())
        || previous.history_digest.as_deref() != Some(input.history_digest.as_str())
        || counter(previous.covered_input_sequence, "checkpoint input cursor")?
            != input.covered_input_sequence
        || counter(previous.effect_watermark, "checkpoint effect cursor")? != input.effect_watermark
    {
        return Err(DurableTaskRefusal::ReplayConflict.into());
    }
    let pin: Pin = sqlx::query_as(include_str!("sql/pin.sql"))
        .bind(durable_task_guard::wire(&input.pin_id)?)
        .bind(checkpoint)
        .fetch_one(&mut *connection)
        .await
        .map_err(query("read committed checkpoint pin receipt"))?;
    previous.wire(&pin, true)
}

/// Makes the plan's repository base ready under the manifest it saved.
///
/// # Errors
/// Another plan retired this unsaved base, judging its saver gone: a
/// checkpoint over it could never be restored.
async fn retain_base(
    connection: &mut PgConnection,
    plan: &mut Plan,
    input: &CheckpointCommitInput,
) -> Result<()> {
    let base_ready = sqlx::query(include_str!("sql/base_ready.sql"))
        .bind(&plan.base_id)
        .bind(&input.manifest_root)
        .execute(connection)
        .await
        .map_err(query("retain independently owned verified repository base"))?;
    if base_ready.rows_affected() == 1 {
        plan.base_manifest_root = Some(input.manifest_root.clone());
    }
    // Neither made ready now nor ready before: the base was retired.
    if plan.base_manifest_root.is_none() {
        return Err(DurableTaskRefusal::BaseRetired.into());
    }
    Ok(())
}

/// The runners to tell that the base `plan` saved is ready: every runner with
/// a live task run in its workspace, since any may hold a capture waiting for
/// it. None for a capture that saved no base.
async fn base_waiters(connection: &mut PgConnection, plan: &Plan) -> Result<Vec<Uuid7>> {
    if plan.mode()? != CheckpointMode::RetainBase {
        return Ok(Vec::new());
    }
    sqlx::query_scalar(include_str!("sql/base_waiters.sql"))
        .bind(&plan.base_id)
        .bind(crate::run::sql::RUN_STATUS_ACTIVE)
        .fetch_all(connection)
        .await
        .map_err(query("read the runners a ready base wakes"))
}

/// Tells each runner in `waiting` that a base is ready, once the commit that
/// made it so is durable. A lost message costs its waiter one back-off pause.
async fn wake(tasks: &DurableTasks, waiting: Vec<Uuid7>) {
    for runner in waiting {
        let publication = afd_bus::Command::BaseReady
            .publish(&tasks.runs.streams(), &runner)
            .await;
        afd_bus::observe_notification(&afd_bus::Subject::RunnerCommand(runner), publication);
    }
}

/// Proves the plan's upload complete, makes it ready, moves the base or the
/// task's recovery pointer to it, and turns the writer pin into durable
/// references; then reads the plan back as it now stands.
async fn mark_ready(
    connection: &mut PgConnection,
    owned: &execution::Owned,
    mut plan: Plan,
    pin: &Pin,
    input: &CheckpointCommitInput,
    build_cache: af_wire::durable_task::BuildCacheCaps,
) -> Result<Plan> {
    fresh(owned, &plan, input)?;
    accept(connection, &plan, pin, &input.uploaded).await?;
    verify_manifest(connection, &plan, input, build_cache).await?;
    let covered_input_sequence = sql_counter(input.covered_input_sequence, "input cursor")?;
    let effect_watermark = sql_counter(input.effect_watermark, "effect cursor")?;
    let ready = sqlx::query(include_str!("sql/plan_ready.sql"))
        .bind(&plan.id)
        .bind(&input.manifest_root)
        .bind(&input.history_digest)
        .bind(covered_input_sequence)
        .bind(effect_watermark)
        .execute(&mut *connection)
        .await
        .map_err(query("publish complete verified checkpoint manifest"))?;
    if ready.rows_affected() == 1 {
        plan.manifest_root = Some(input.manifest_root.clone());
        plan.history_digest = Some(input.history_digest.clone());
        plan.covered_input_sequence = covered_input_sequence;
        plan.effect_watermark = effect_watermark;
        plan.ready = true;
    }
    if plan.mode()? == CheckpointMode::RetainBase {
        retain_base(connection, &mut plan, input).await?;
    } else {
        sqlx::query(include_str!("sql/durable_task_checkpoint.sql"))
            .bind(&plan.durable_task_id)
            .bind(&plan.id)
            .execute(&mut *connection)
            .await
            .map_err(query("advance the task's recovery pointer once"))?;
    }
    sqlx::query(include_str!("sql/pin_release.sql"))
        .bind(&pin.id)
        .bind(&plan.owner_run_id)
        .bind(plan.owner_fence)
        .execute(&mut *connection)
        .await
        .map_err(query(
            "convert live writer pin to durable manifest references",
        ))?;
    Ok(plan)
}

/// A delta publishes only over the generation it was planned against, and a
/// save only over the cursors the task still holds.
fn fresh(owned: &execution::Owned, plan: &Plan, input: &CheckpointCommitInput) -> Result<()> {
    let parent = plan.parent_id.as_ref().map(Uuid7::as_str);
    if input.covered_input_sequence != owned.snapshot.context.covered_input_sequence
        || input.effect_watermark > owned.snapshot.context.confirmed_effect_watermark
        || parent.is_some() && owned.snapshot.context.checkpoint_id.as_deref() != parent
    {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(())
}

/// The notice that a save fits again, when a streak of refused ones was open.
async fn resumed(
    connection: &mut PgConnection,
    owned: &execution::Owned,
    plan: &Plan,
) -> Result<Announcement> {
    Saver {
        workspace: &owned.current.workspace_id,
        fleet: &owned.current.fleet_id,
        scope: super::objects::scope(plan)?,
        task: owned.current.durable_task_id.as_ref(),
    }
    .resumed(connection)
    .await
}

/// Records the uploads the runner saw accepted, under the workspace's storage
/// lock, before the manifest's completeness is proved. The pin the guard
/// judged live by the daemon's clock is judged again by the database's, which
/// is the clock a registration's supersede reads.
async fn accept(
    connection: &mut PgConnection,
    plan: &Plan,
    pin: &Pin,
    uploaded: &[String],
) -> Result<()> {
    let uploaded = uploaded
        .iter()
        .map(|id| durable_task_guard::id(id, "uploaded"))
        .collect::<Result<Vec<_>>>()?;
    super::lock_thread_storage(connection, &plan.workspace_id, &plan.lock_scope_key()).await?;
    let live: bool = sqlx::query_scalar(include_str!("sql/pin_live_now.sql"))
        .bind(&pin.id)
        .fetch_one(&mut *connection)
        .await
        .map_err(query("judge the writer pin by the database clock"))?;
    if !live {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    super::accept(
        connection,
        &plan.workspace_id,
        (&plan.id, &plan.owner_run_id, plan.owner_fence),
        &uploaded,
    )
    .await
}
