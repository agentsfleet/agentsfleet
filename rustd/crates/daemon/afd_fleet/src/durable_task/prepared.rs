//! What one tool call's binding item became after its checks: a new task, or
//! fleet-written steering text for an unfinished one.

use super::PreparedDurableTask;
use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskInputAction;

#[derive(Debug, Clone)]
pub(super) enum PreparedItem {
    /// A task whose objective the fleet wrote, judged against its own statements.
    New { task: PreparedDurableTask },
    /// Fleet-written text handed to an unfinished task of the same fleet.
    Steer {
        durable_task_id: Uuid7,
        text: String,
    },
}

impl PreparedItem {
    pub(super) const fn action(&self) -> DurableTaskInputAction {
        match self {
            Self::New { .. } => DurableTaskInputAction::NewWork,
            Self::Steer { .. } => DurableTaskInputAction::Steer,
        }
    }
}
