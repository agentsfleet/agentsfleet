//! One binding item's checks and target reads, before the bind transaction.

use af_fleet_runtime::config::RepositoryBinding;
use af_wire::durable_task::{DurableTaskBindingItem, DurableTaskRequestedTarget};

use super::super::{
    DurableTaskRefusal, DurableTaskRun, DurableTasks, PreparedDurableTask, PreparedItem, decision,
    guard,
};
use crate::Result;

/// `item` as the bind writes it: a new task whose objective the fleet wrote,
/// or steering text for the unfinished task it names.
///
/// # Errors
/// Statements the parser refuses, a target the fleet's approved access does
/// not reach, and a malformed task identifier.
pub(super) async fn prepare(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    item: &DurableTaskBindingItem,
) -> Result<PreparedItem> {
    match item {
        DurableTaskBindingItem::NewWork {
            title,
            objective,
            target,
            statements,
        } => {
            let parsed = decision::compile::statements(statements)?;
            tasks
                .dependencies
                .policy
                .new_work(title, objective, &parsed)?;
            let questions = decision::compile::questions(&parsed)?;
            let binding = approved_binding(tasks, run).await?;
            let target = self::target(tasks, run, target, binding.as_ref()).await?;
            let goal_digest = af_core::etag::sha256_hex(
                &serde_json::to_vec(&(objective.as_str(), &questions))
                    .map_err(af_core::json::Unreadable::from)?,
            );
            Ok(PreparedItem::New {
                task: PreparedDurableTask {
                    title: title.clone(),
                    objective: objective.clone(),
                    questions,
                    goal_digest,
                    target_json: target.to_string(),
                    limits: tasks.dependencies.policy.limits(),
                },
            })
        }
        DurableTaskBindingItem::Steer {
            durable_task_id,
            text,
        } => Ok(PreparedItem::Steer {
            durable_task_id: guard::id(durable_task_id, "durable_task_id")?,
            text: text.clone(),
        }),
    }
}

/// The GitHub scope a person approved for the run's fleet, as it stands now.
async fn approved_binding(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
) -> Result<Option<RepositoryBinding>> {
    let scope = guard::run_scope(tasks.runs.pool(), run).await?;
    let mut connection = tasks.runs.pool().acquire().await?;
    crate::run::Runs::approved_binding_on(&mut connection, &scope.fleet_id).await
}

async fn target(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    target: &DurableTaskRequestedTarget,
    binding: Option<&RepositoryBinding>,
) -> Result<serde_json::Value> {
    match target {
        DurableTaskRequestedTarget::ApiOnly => Ok(serde_json::json!({"kind":"api_only"})),
        DurableTaskRequestedTarget::ExistingPr { repository, number } => {
            tasks
                .dependencies
                .storage
                .as_ref()
                .ok_or(DurableTaskRefusal::StorageUnavailable)?
                .verify_bucket()
                .await?;
            let github = tasks
                .dependencies
                .github
                .as_ref()
                .ok_or(DurableTaskRefusal::InvalidTarget)?;
            serde_json::to_value(github.prepare(run, binding, repository, *number).await?)
                .map_err(|source| af_core::json::Unreadable::from(source).into())
        }
    }
}
