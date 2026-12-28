//! A source turn's plan and all its task bindings commit together.

mod commit;
mod input;
mod insert;
mod prepare;
pub(super) mod replay;
pub(crate) mod source;
mod write;

use super::{DurableTaskBindings, DurableTaskRun, DurableTaskScope, DurableTasks, PreparedPlan};
#[cfg(any(test, feature = "test-util"))]
use super::{guard, transaction};
use crate::error::Result;
#[cfg(any(test, feature = "test-util"))]
use crate::error::query;

const CONTEXT: &str = "bind a task plan";

/// What an accepted input stores as its interpretation: a tool sends none, so
/// the accepted text is the input's whole meaning.
pub(in crate::durable_task) const NO_INTERPRETATION: &str = "";

#[cfg(any(test, feature = "test-util"))]
enum ExistingOrScope {
    Replayed(Box<DurableTaskBindings>),
    Missing(DurableTaskScope),
}

/// A saved plan's replay, else [`bind_with_scope`], under the operation's trace and
/// outcome label: the lifecycle's test-only entry point, kept beside what it
/// wraps.
#[cfg(any(test, feature = "test-util"))]
pub(super) fn observed_bind<'a>(
    tasks: &'a DurableTasks,
    run: DurableTaskRun<'a>,
    plan: &'a PreparedPlan,
) -> super::DurableTaskFuture<'a, DurableTaskBindings> {
    use af_observability::metrics::label::durable_task::{
        DurableTaskOperation, DurableTaskOutcome,
    };

    let span = tracing::info_span!("task_bind", run_id = run.run_id.as_str());
    super::observe::traced(
        DurableTaskOperation::Bind,
        async move {
            // The runner's entry point reads a saved plan before it prepares one
            // (`bindings::accept`); this one has no caller above it to do that.
            match existing_or_scope(tasks, run, plan).await? {
                ExistingOrScope::Replayed(accepted) => Ok(*accepted),
                ExistingOrScope::Missing(scope) => bind_with_scope(tasks, run, plan, scope).await,
            }
        },
        |bindings| {
            if bindings.replayed {
                DurableTaskOutcome::Replayed
            } else {
                DurableTaskOutcome::Accepted
            }
        },
        span,
    )
}

pub(super) async fn bind_with_scope(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    plan: &PreparedPlan,
    scope: DurableTaskScope,
) -> Result<DurableTaskBindings> {
    let (identities, continuations) = prepare::identities(tasks, &scope, plan).await?;
    let prepared = prepare_turns(tasks, &continuations).await?;
    let committed = commit::commit(
        tasks,
        run,
        plan,
        &scope,
        identities,
        &continuations,
        prepared,
    )
    .await?;
    if !committed.bindings.replayed {
        // Only an item that carried a wake queues a turn, so each queued
        // ordinal names one.
        let queued = committed.queued.iter();
        for wake in queued.filter_map(|ordinal| continuations.get(*ordinal)?.as_ref()) {
            wake.continuation.confirm(tasks).await;
        }
        announce(tasks, run, &scope, &committed.announced).await;
    }
    Ok(committed.bindings)
}

async fn prepare_turns<'a>(
    tasks: &DurableTasks,
    continuations: &'a [Option<prepare::Wake>],
) -> Result<Vec<Option<afd_turns::PreparedTurn<'a>>>> {
    // Budget sampling precedes locks; staging uses the caller's transaction.
    let mut prepared = Vec::with_capacity(continuations.len());
    for wake in continuations {
        prepared.push(match wake {
            Some(wake) => Some(tasks.turns.prepare(wake.continuation.turn()).await?),
            None => None,
        });
    }
    Ok(prepared)
}

#[cfg(any(test, feature = "test-util"))]
async fn existing_or_scope(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    plan: &PreparedPlan,
) -> Result<ExistingOrScope> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let current = guard::replay_run(&mut tx, run).await?;
    let outcome = match replay::read(&mut tx, &current, plan).await? {
        Some(saved) => ExistingOrScope::Replayed(Box::new(saved)),
        None => ExistingOrScope::Missing(DurableTaskScope {
            fleet_id: current.fleet_id,
            workspace_id: current.workspace_id,
        }),
    };
    tx.commit().await.map_err(query(CONTEXT))?;
    transaction::recycle(connection);
    Ok(outcome)
}

async fn announce(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    scope: &DurableTaskScope,
    announced: &[(af_core::id::Uuid7, u64)],
) {
    for (task, resource_version) in announced {
        tasks.publish_changed(scope, task, *resource_version).await;
        let (event, durable_task_id, run_id, reason) = (
            &"dt_transition",
            task.as_str(),
            run.run_id.as_str(),
            &"admitted",
        );
        tracing::info!(event, durable_task_id, run_id, reason);
    }
}
