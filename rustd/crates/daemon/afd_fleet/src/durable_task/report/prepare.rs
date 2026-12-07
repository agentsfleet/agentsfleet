//! Network observations finish before the report's financial transaction starts.

use super::PreparedReport;
use crate::durable_task::github::{BoundPr, LiveHead, Reader, status::Snapshot};
use crate::{
    Result,
    durable_task::{
        DurableTaskRun, DurableTaskScope, DurableTasks, continuation::Continuation, decision,
        execution, guard, read, transaction,
    },
    error::query,
};
use af_wire::{
    durable_task::{
        DurableTaskDisposition, DurableTaskEffectState, DurableTaskReport, DurableTaskState,
        DurableTaskTarget,
    },
    report::{FailureClass, ReportRequest},
};

pub(super) async fn prepare(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &DurableTaskReport,
) -> Result<Option<PreparedReport>> {
    if garde::Validate::validate(input).is_err() {
        return Ok(None);
    }
    let prepared = snapshot(tasks, run, input).await;
    let (owned, target, stop) = match prepared {
        Ok(value) => value,
        Err(fault) if fault.is_datastore_unavailable() => return Err(fault),
        Err(fault) => {
            tracing::warn!(event = "dt_report_evidence_refused", run_id = run.run_id.as_str(), error_code = %fault.code());
            return Ok(None);
        }
    };
    // A WAIT reads the head, and so does a stop of a task that published: the
    // wait is armed on what it shows. A completion reads nothing, because held
    // statements end a task done.
    let waiting = input.disposition == DurableTaskDisposition::Waiting;
    let published = input.disposition == DurableTaskDisposition::Blocked
        && owned.snapshot.context.confirmed_effect_watermark > 0;
    let read = match &target {
        Some(target) if waiting || published => read_dependency(tasks, run, &owned, target).await,
        _ => None,
    };
    let (dependency, reader) = match read {
        Some((evidence, reader)) => (Some(evidence), reader),
        // A WAIT with no head to arm on is refused; a stop is blocked unarmed.
        None if waiting => return Ok(None),
        None => (None, None),
    };
    // `execution::load` matched this id to the run's own task, so it parses.
    let durable_task_id = guard::id(&input.durable_task.durable_task_id, "durable_task_id")?;
    let wake = wake(&owned, &durable_task_id)?;
    Ok(Some(PreparedReport {
        tasks: tasks.clone(),
        run_id: run.run_id.clone(),
        runner_id: run.runner_id.clone(),
        durable_task_id,
        scope: owned.scope,
        snapshot: owned.snapshot,
        input: Some(input.clone()),
        target,
        dependency,
        reader,
        wake,
        stop,
        restart_on_moved_head: false,
        moved_head: None,
    }))
}

/// Checks a task run reporting without a semantic disposition (e.g., stopped
/// after a moved-head publish refusal or failed fresh-checkout verification)
/// so it can restart `ready` on the live pull-request head without overwriting
/// its saved checkpoint.
pub(super) async fn prepare_moved_head(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    request: &ReportRequest<'_>,
) -> Result<Option<PreparedReport>> {
    let loaded = load_running_pr(tasks, run).await;
    let Some((scope, durable_task_id, snapshot, target, already_moved)) = (match loaded {
        Ok(value) => value,
        Err(fault) if fault.is_datastore_unavailable() => return Err(fault),
        Err(_) => return Ok(None),
    }) else {
        return Ok(None);
    };
    let moved_head = if already_moved {
        None
    } else if request.failure_reason == Some(FailureClass::StartupPosture) {
        read_moved_head(tasks, run, &target).await
    } else {
        None
    };
    if !already_moved && moved_head.is_none() {
        return Ok(None);
    }
    let generation = snapshot
        .context
        .generation
        .checked_add(1)
        .ok_or(crate::durable_task::DurableTaskRefusal::LimitExhausted)?;
    let wake = Some(Continuation::new(
        &scope,
        &durable_task_id,
        generation,
        &snapshot.context.objective,
    ));
    Ok(Some(PreparedReport {
        tasks: tasks.clone(),
        run_id: run.run_id.clone(),
        runner_id: run.runner_id.clone(),
        durable_task_id,
        scope,
        snapshot,
        input: None,
        target: Some(target),
        dependency: None,
        reader: None,
        wake,
        stop: None,
        restart_on_moved_head: true,
        moved_head,
    }))
}

async fn load_running_pr(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
) -> Result<
    Option<(
        DurableTaskScope,
        af_core::id::Uuid7,
        super::super::DurableTaskSnapshot,
        BoundPr,
        bool,
    )>,
> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let current = guard::run(&mut tx, run).await?;
    let Some(durable_task_id) = current.durable_task_id.clone() else {
        return Ok(None);
    };
    let scope = DurableTaskScope {
        fleet_id: current.fleet_id.clone(),
        workspace_id: current.workspace_id.clone(),
    };
    let snapshot = read::on(&mut tx, &scope, &durable_task_id).await?;
    if snapshot.context.state != DurableTaskState::Running
        || matches!(snapshot.context.target, DurableTaskTarget::ApiOnly)
    {
        return Ok(None);
    }
    let target: sqlx::types::Json<BoundPr> =
        sqlx::query_scalar(include_str!("../sql/native_target.sql"))
            .bind(&durable_task_id)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(query("read running task target for moved-head check"))?;
    let already_moved: bool = sqlx::query_scalar(include_str!("../sql/head_moved_in_run.sql"))
        .bind(&durable_task_id)
        .bind(run.run_id)
        .bind(DurableTaskEffectState::Refused.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(query("check refused moved-head effect for run"))?;
    tx.commit()
        .await
        .map_err(query("finish moved-head report check"))?;
    transaction::recycle(connection);
    Ok(Some((
        scope,
        durable_task_id,
        snapshot,
        target.0,
        already_moved,
    )))
}

async fn read_moved_head(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    target: &BoundPr,
) -> Option<(String, LiveHead)> {
    let github = tasks.dependencies.github.as_ref()?;
    let session = github.read_session(run, &target.repository).await.ok()?;
    match target.live_head(&session).await {
        Ok(Some(moved)) => Some((target.head.clone(), moved)),
        Ok(None) | Err(_) => None,
    }
}

/// The continuation a report may stage if it continues, its wait already
/// finished, or an unread input arrived before commit (`M265_001` §6).
fn wake(
    owned: &execution::Owned,
    durable_task_id: &af_core::id::Uuid7,
) -> Result<Option<Continuation>> {
    let generation = owned
        .snapshot
        .context
        .generation
        .checked_add(1)
        .ok_or(crate::durable_task::DurableTaskRefusal::LimitExhausted)?;
    Ok(Some(Continuation::new(
        &owned.scope,
        durable_task_id,
        generation,
        &owned.snapshot.context.objective,
    )))
}

/// The bound pull request's head and checks, and the credential that read
/// them; none when either cannot be read, which the caller refuses.
async fn read_dependency(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    owned: &execution::Owned,
    target: &BoundPr,
) -> Option<(Snapshot, Option<Reader>)> {
    let github = tasks.dependencies.github.as_ref()?;
    let session = match github.read_session(run, &target.repository).await {
        Ok(session) => session,
        Err(fault) => {
            tracing::warn!(event = "dt_report_read_authority_refused", run_id = run.run_id.as_str(), error_code = %fault.code());
            return None;
        }
    };
    // Kept before the run's deadline narrows it: the wait this report may arm
    // is read once more after the run is released.
    let reader = session.reader();
    let deadline = owned
        .current
        .run_expires_at
        .min(owned.current.thread_expires_at);
    match session.with_deadline(deadline).status(target).await {
        Ok(evidence) => Some((evidence, reader)),
        Err(fault) => {
            tracing::warn!(event = "dt_report_dependency_unavailable", run_id = run.run_id.as_str(), error_code = %fault.code());
            None
        }
    }
}

async fn snapshot(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &DurableTaskReport,
) -> Result<(
    execution::Owned,
    Option<BoundPr>,
    Option<af_wire::decision::GoalStop>,
)> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let owned = execution::load(&mut tx, run, &input.durable_task).await?;
    let stop = decision::goal(&mut tx, run, input, &owned.snapshot.context).await?;
    let target = if matches!(owned.snapshot.context.target, DurableTaskTarget::ApiOnly) {
        None
    } else {
        let target: sqlx::types::Json<BoundPr> =
            sqlx::query_scalar(include_str!("../sql/native_target.sql"))
                .bind(guard::wire(&input.durable_task.durable_task_id)?)
                .bind(&owned.scope.fleet_id)
                .bind(&owned.scope.workspace_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(query("read native report target"))?;
        let binding = crate::run::Runs::approved_binding_on(&mut tx, &owned.scope.fleet_id).await?;
        target.within(binding.as_ref())?;
        crate::durable_task::Github::hold_authority(&mut tx, &owned.scope, target.installation_id)
            .await?;
        Some(target.0)
    };
    tx.commit()
        .await
        .map_err(query("finish native report preparation"))?;
    transaction::recycle(connection);
    Ok((owned, target, stop))
}
