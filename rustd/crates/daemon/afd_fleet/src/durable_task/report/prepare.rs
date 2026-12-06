//! Network observations finish before the report's financial transaction starts.

use super::PreparedReport;
use crate::durable_task::github::{BoundPr, Reader, status::Snapshot};
use crate::{
    Result,
    durable_task::{
        DurableTaskRun, DurableTasks, continuation::Continuation, decision, execution, guard,
        transaction,
    },
    error::query,
};
use af_wire::durable_task::{DurableTaskDisposition, DurableTaskReport, DurableTaskTarget};

pub(super) async fn prepare(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &DurableTaskReport,
) -> Result<Option<PreparedReport>> {
    if garde::Validate::validate(input).is_err() {
        return Ok(None);
    }
    let prepared = snapshot(tasks, run, input).await;
    let (owned, source, target, stop) = match prepared {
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
    let wake = wake(
        input,
        &owned,
        &durable_task_id,
        &source,
        dependency.as_ref().zip(target.as_ref()),
    )?;
    Ok(Some(PreparedReport {
        tasks: tasks.clone(),
        run_id: run.run_id.clone(),
        runner_id: run.runner_id.clone(),
        durable_task_id,
        scope: owned.scope,
        snapshot: owned.snapshot,
        input: input.clone(),
        target,
        dependency,
        reader,
        wake,
        stop,
    }))
}

/// The continuation a report stages: a `Continue` always, and a `Waiting`
/// whose bound head's checks already finished; none otherwise.
fn wake(
    input: &DurableTaskReport,
    owned: &execution::Owned,
    durable_task_id: &af_core::id::Uuid7,
    source: &af_core::id::Uuid7,
    read: Option<(&Snapshot, &BoundPr)>,
) -> Result<Option<Continuation>> {
    let finished = read.is_some_and(|(status, target)| status.checks_finished(target));
    let needs_continuation = input.disposition == DurableTaskDisposition::Continue
        || input.disposition == DurableTaskDisposition::Waiting && finished;
    if !needs_continuation {
        return Ok(None);
    }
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
        source,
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
    af_core::id::Uuid7,
    Option<BoundPr>,
    Option<af_wire::decision::GoalStop>,
)> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let owned = execution::load(&mut tx, run, &input.durable_task).await?;
    let stop = decision::goal(&mut tx, run, input, &owned.snapshot.context).await?;
    let source = owned.current.source_turn_id.clone();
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
    Ok((owned, source, target, stop))
}
