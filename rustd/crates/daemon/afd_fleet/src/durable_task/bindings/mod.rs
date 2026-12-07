//! A run's task tool binds one model-written item to durable work, keyed per call.
//!
//! The fleet's own model calls `task_start` or `task_input`, and the verb
//! takes it at its word: no decision call authorizes the binding. What the
//! daemon proves is whose turn it came from — a person's message or a task stop
//! report held by the run — and, for new work, that its target and statements
//! hold. Remote target reads run outside the bind transaction, which then
//! commits through `accept`.

use super::{DurableTaskRun, DurableTasks, PreparedPlan, accept, guard, transaction};
use crate::Result;
use af_wire::durable_task::{
    DurableTaskBindingsInput, DurableTaskBindingsResponse, DurableTaskItemBinding,
};

mod preparation;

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
    if let Some(accepted) = accept::existing(tasks, run, &plan).await? {
        return Ok(response(accepted));
    }
    preflight_source(tasks, run, &plan).await?;
    for item in &input.items {
        plan.items
            .push(preparation::prepare(tasks, run, item).await?);
    }
    Ok(response(accept::bind(tasks, run, &plan).await?))
}

/// Proves the source turn is held by the run and allowed to start or steer tasks,
/// before any remote target read.
async fn preflight_source(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    plan: &PreparedPlan,
) -> Result<()> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let current = guard::run(&mut tx, run).await?;
    let source = accept::source::lock(&mut tx, run, &current, plan).await?;
    accept::source::check_human(&source)?;
    tx.commit()
        .await
        .map_err(crate::error::query("finish task binding preflight"))?;
    transaction::recycle(connection);
    Ok(())
}

fn response(accepted: super::DurableTaskBindings) -> DurableTaskBindingsResponse<'static> {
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
