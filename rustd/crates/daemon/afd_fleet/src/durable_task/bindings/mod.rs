//! A run's task tool binds one model-written item to durable work, keyed per call.
//!
//! The daemon verifies that the run holds the source turn. People and task
//! reports can start and steer tasks. Automated events can start work or reuse
//! an active PR target. Target reads precede the transaction that binds the task.

use super::{
    DurableTaskBindings, DurableTaskRun, DurableTaskScope, DurableTasks, PreparedPlan, accept,
    guard, transaction,
};
use crate::Result;
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskBindingsResponse,
    DurableTaskItemBinding,
};

mod preparation;

enum Preflight {
    Replayed(Box<DurableTaskBindings>),
    Ready(DurableTaskScope),
}

pub(super) async fn accept(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &garde::Valid<DurableTaskBindingsInput>,
) -> Result<DurableTaskBindingsResponse<'static>> {
    let digest = af_core::etag::sha256_hex(
        &serde_json::to_vec(&input.interpretation()).map_err(af_core::json::Unreadable::from)?,
    );
    let mut plan = PreparedPlan {
        source_turn_id: guard::id(&input.source_turn_id, "source_turn_id")?,
        binding_key: guard::id(&input.operation_id, "operation_id")?,
        digest,
        items: Vec::new(),
    };
    let scope = match preflight(tasks, run, &plan, &input.items).await? {
        Preflight::Replayed(accepted) => return Ok(response(*accepted)),
        Preflight::Ready(scope) => scope,
    };
    for item in &input.items {
        plan.items
            .push(preparation::prepare(tasks, run, item).await?);
    }
    Ok(response(
        accept::bind_with_scope(tasks, run, &plan, scope).await?,
    ))
}

/// Checks for a saved replay receipt, and otherwise proves the source turn is
/// held by the run and allowed to start or steer tasks, in one shared-lock
/// transaction before any remote target read.
async fn preflight(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    plan: &PreparedPlan,
    items: &[DurableTaskBindingItem],
) -> Result<Preflight> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let current = guard::replay_run(&mut tx, run).await?;
    if let Some(accepted) = accept::replay::read(&mut tx, &current, plan).await? {
        tx.commit()
            .await
            .map_err(crate::error::query("finish task binding replay"))?;
        transaction::recycle(connection);
        return Ok(Preflight::Replayed(Box::new(accepted)));
    }
    let source = accept::source::read(&mut tx, &current, &plan.source_turn_id).await?;
    accept::source::check_assignment(&source, run, &current, &plan.source_turn_id)?;
    accept::source::check(&source, items.iter().map(DurableTaskBindingItem::action))?;
    tx.commit()
        .await
        .map_err(crate::error::query("finish task binding preflight"))?;
    transaction::recycle(connection);
    Ok(Preflight::Ready(DurableTaskScope {
        fleet_id: current.fleet_id,
        workspace_id: current.workspace_id,
    }))
}

fn response(accepted: DurableTaskBindings) -> DurableTaskBindingsResponse<'static> {
    DurableTaskBindingsResponse {
        replayed: accepted.replayed,
        execution_deadline: accepted.execution_deadline,
        current_durable_task: accepted.current_durable_task,
        items: accepted
            .items
            .into_iter()
            .map(|item| DurableTaskItemBinding {
                item_id: item.item_id.to_string(),
                durable_task_id: item.durable_task_id.map(|task| task.to_string()),
                durable_task_generation: item.durable_task_generation,
                action: item.action,
                applies_here: item.applies_here,
                input_sequence: item.input_sequence,
            })
            .collect(),
    }
}
