//! Allocate a complete immutable capture plan before any transfer authorization.

use super::{guard, plan_replay::replay_existing, row::Plan};
use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal, DurableTaskRun, DurableTasks, execution,
        github::StoredTarget,
        guard as durable_task_guard,
        row::{sql_counter, sql_small_counter},
        transaction,
    },
    error::query,
};
use af_core::clock;
use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointMode, CheckpointPlan, CheckpointPlanInput};
use sqlx::{PgConnection, types::Json};

pub(in crate::durable_task) async fn create(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &garde::Valid<CheckpointPlanInput>,
) -> Result<CheckpointPlan> {
    let _configured = guard::storage(tasks)?;
    let digest = request_digest(input)?;
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let (current, task) = load_run_task(&mut tx, run, &input.durable_task.durable_task_id).await?;
    let scope = super::receipt_scope(&current.workspace_id, &task);
    if let Some(response) = replay_existing(&mut tx, &scope, &task, &digest, input).await? {
        tx.commit()
            .await
            .map_err(query("finish checkpoint plan replay"))?;
        transaction::recycle(connection);
        return Ok(response);
    }
    let response = allocate_plan(
        tasks,
        &mut tx,
        run,
        input,
        current,
        &task,
        (&digest, &scope),
    )
    .await?;
    tx.commit()
        .await
        .map_err(query("commit checkpoint plan and writer pin"))?;
    transaction::recycle(connection);
    super::wake_maintenance(&tasks.runs.streams()).await;
    Ok(response)
}

async fn load_run_task(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: DurableTaskRun<'_>,
    expected: &str,
) -> Result<(durable_task_guard::RunRow, Uuid7)> {
    let current = durable_task_guard::run(tx, run).await?;
    let task = current
        .durable_task_id
        .clone()
        .filter(|task| task.as_str() == expected)
        .ok_or(DurableTaskRefusal::NotFound)?;
    Ok((current, task))
}

async fn allocate_plan(
    tasks: &DurableTasks,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: DurableTaskRun<'_>,
    input: &garde::Valid<CheckpointPlanInput>,
    current: durable_task_guard::RunRow,
    task: &Uuid7,
    receipt: (&str, &str),
) -> Result<CheckpointPlan> {
    let owned = execution::on_current(tx, current, &input.durable_task).await?;
    let scope_target = target(
        tx,
        task,
        &owned.current.fleet_id,
        input.commit_oid.as_deref(),
    )
    .await?;
    if input.mode == CheckpointMode::RetainBase && input.base_id.is_some() {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    parent(tx, input, &owned, task).await?;
    retire_stale_captures(tx, task, run, &owned, &scope_target, input.mode).await?;
    let id = allocate(tasks, tx, run, input, &owned, receipt, scope_target).await?;
    let plan = Plan::load(tx, &id, task).await?;
    let pin = super::pins::insert(tasks, tx, &owned, &plan, run, "writer").await?;
    plan.wire(&pin, false)
}

async fn retire_stale_captures(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task: &Uuid7,
    run: DurableTaskRun<'_>,
    owned: &execution::Owned,
    scope_target: &Target,
    mode: CheckpointMode,
) -> Result<()> {
    let lock_scope = match scope_target {
        Target::Repository { repository, .. } => {
            format!("{}:{repository}", owned.current.workspace_id)
        }
        Target::ApiOnly { .. } => task.as_str().to_owned(),
    };
    super::lock_thread_storage(tx, &owned.current.workspace_id, &lock_scope).await?;
    sqlx::query(include_str!("sql/abandon_capture.sql"))
        .bind(task)
        .bind(run.run_id)
        .bind(owned.current.fence)
        .bind(mode == CheckpointMode::Incremental)
        .bind(CheckpointMode::Incremental.as_str())
        .execute(&mut **tx)
        .await
        .map_err(query(
            "abandon stale or superseded checkpoint capture ownership",
        ))?;
    if let Target::Repository { repository, .. } = scope_target {
        sqlx::query(include_str!("sql/retire_unfinished_base.sql"))
            .bind(&owned.current.workspace_id)
            .bind(repository)
            .bind(crate::run::sql::RUN_STATUS_ACTIVE)
            .execute(&mut **tx)
            .await
            .map_err(query("retire abandoned unfinished repository bases"))?;
    }
    Ok(())
}

/// A delta is applied over the task's current checkpoint, over the same
/// retained base, and over nothing else; a retained base is always full.
async fn parent(
    connection: &mut PgConnection,
    input: &CheckpointPlanInput,
    owned: &execution::Owned,
    task: &Uuid7,
) -> Result<()> {
    let Some(parent) = &input.parent else {
        return Ok(());
    };
    if input.mode != CheckpointMode::Incremental
        || owned.snapshot.context.checkpoint_id.as_deref() != Some(parent.as_str())
    {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let base: Option<Uuid7> = sqlx::query_scalar(include_str!("sql/parent_base.sql"))
        .bind(durable_task_guard::wire(parent)?)
        .bind(task)
        .bind(CheckpointMode::Incremental.as_str())
        .fetch_optional(connection)
        .await
        .map_err(query("read the retained base a delta's parent overlays"))?
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let named = input
        .base_id
        .as_deref()
        .map(durable_task_guard::wire)
        .transpose()?;
    if base != named {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(())
}

fn request_digest(input: &CheckpointPlanInput) -> Result<String> {
    Ok(af_core::etag::sha256_hex(
        &serde_json::to_vec(&(
            &input.durable_task,
            &input.operation_id,
            input.mode,
            &input.parent,
            &input.base_id,
            &input.commit_oid,
            input.format_version,
            &input.toolbox_digest,
            &input.sandbox,
            input.page_count,
            input.new_bytes,
            input.logical_bytes,
            input.entry_count,
        ))
        .map_err(af_core::json::Unreadable::from)?,
    ))
}

enum Target {
    Repository { repository: String, commit: String },
    ApiOnly { fleet: Uuid7 },
}

async fn allocate(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    input: &CheckpointPlanInput,
    owned: &execution::Owned,
    (digest, scope): (&str, &str),
    target: Target,
) -> Result<Uuid7> {
    let (repository, scope_id, commit) = match target {
        Target::Repository { repository, commit } => (Some(repository), None, Some(commit)),
        Target::ApiOnly { fleet } => (None, Some(fleet), None),
    };
    let task = owned
        .current
        .durable_task_id
        .as_ref()
        .ok_or(DurableTaskRefusal::NotFound)?;
    // A `u32` always fits the `usize` of every target this daemon builds for.
    let page_count = usize::try_from(input.page_count).unwrap_or(usize::MAX);
    let mut pages = std::iter::repeat_with(|| tasks.runs.entropy().uuid7(clock::now()))
        .take(page_count)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let base = super::base::select(
        tasks,
        connection,
        input,
        &owned.current.workspace_id,
        repository.as_deref(),
        commit.as_deref(),
        &mut pages,
    )
    .await?;
    let id = tasks.runs.entropy().uuid7(clock::now())?;
    let ready_base = base
        .as_ref()
        .filter(|base| input.mode == CheckpointMode::RetainBase && base.ready);
    let (engine, guest_agent) = super::sandbox::columns(input.sandbox.as_ref());
    sqlx::query(include_str!("sql/plan_insert.sql"))
        .bind(&id)
        .bind(task)
        .bind(&owned.current.fleet_id)
        .bind(&owned.current.workspace_id)
        .bind(sql_counter(
            input.durable_task.generation,
            "checkpoint task generation",
        )?)
        .bind(sql_counter(
            owned.snapshot.context.stop_generation,
            "checkpoint stop generation",
        )?)
        .bind(durable_task_guard::wire(&input.operation_id)?)
        .bind(digest)
        .bind(input.mode.as_str())
        .bind(repository.as_deref())
        .bind(base.as_ref().map(|base| &base.id))
        .bind(commit.as_deref())
        .bind(sql_small_counter(
            input.format_version,
            "checkpoint format_version",
        )?)
        .bind(&input.toolbox_digest)
        .bind(&pages)
        .bind(sql_counter(input.new_bytes, "checkpoint new_bytes")?)
        .bind(ready_base.map_or(
            sql_counter(input.logical_bytes, "checkpoint logical_bytes")?,
            |base| base.logical_bytes,
        ))
        .bind(ready_base.map_or(
            sql_small_counter(input.entry_count, "checkpoint entry_count")?,
            |base| base.entry_count,
        ))
        .bind(run.run_id)
        .bind(owned.current.fence)
        .bind(tasks.times().transfer_seconds())
        .bind(ready_base.and_then(|base| base.manifest_root.as_deref()))
        .bind(scope)
        .bind(<&str>::from(guard::storage(tasks)?.keys().cipher()))
        .bind(
            input
                .parent
                .as_deref()
                .map(durable_task_guard::wire)
                .transpose()?,
        )
        .bind(engine)
        .bind(guest_agent)
        .bind(scope_id.as_ref())
        .execute(&mut *connection)
        .await
        .map_err(query("persist native checkpoint plan"))?;
    if input.mode == CheckpointMode::Incremental {
        sqlx::query(crate::durable_task::sql::PAGES_ALLOCATE)
            .bind(&id)
            .bind(&pages)
            .execute(&mut *connection)
            .await
            .map_err(query("allocate immutable checkpoint page identities"))?;
    }
    Ok(id)
}

async fn target(
    connection: &mut PgConnection,
    task: &Uuid7,
    fleet: &Uuid7,
    commit: Option<&str>,
) -> Result<Target> {
    let Json(target): Json<StoredTarget> =
        sqlx::query_scalar(include_str!("sql/durable_task_target.sql"))
            .bind(task)
            .fetch_one(connection)
            .await
            .map_err(query("read native recovery repository authority"))?;
    let target = match target {
        StoredTarget::ApiOnly => {
            if commit.is_some() {
                return Err(DurableTaskRefusal::InvalidTarget.into());
            }
            return Ok(Target::ApiOnly {
                fleet: fleet.clone(),
            });
        }
        StoredTarget::ExistingPr(target) => target,
    };
    let Some(commit) = commit.filter(|commit| *commit == target.head.as_str()) else {
        return Err(DurableTaskRefusal::InvalidTarget.into());
    };
    Ok(Target::Repository {
        repository: format!("github:{}", target.repository_id),
        commit: commit.to_owned(),
    })
}
