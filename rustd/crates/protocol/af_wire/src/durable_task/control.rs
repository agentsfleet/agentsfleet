//! Fenced lifecycle controls (`task_control`) issued by a chat run for its fleet's tasks.

use garde::Validate;
use serde::{Deserialize, Serialize};

/// Lifecycle move a run's `task_control` tool may request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DurableTaskControlAction {
    /// Pause admitted work without discarding progress.
    Pause,
    /// Resume paused or blocked work without resetting allowances.
    Resume,
    /// Cancel the task and fence further work.
    Cancel,
}

/// Request body for `POST /v1/runners/me/runs/{run_id}/durable_tasks/{durable_task_id}/control`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskControlInput {
    /// Current run fence proving this run still holds its thread.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Requested lifecycle move; the daemon checks whether the current state allows it.
    #[garde(skip)]
    pub action: DurableTaskControlAction,
}

/// Confirmed task state after a run-fenced lifecycle control.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskControlResponse {
    /// Controlled task identity.
    pub durable_task_id: String,
    /// Resulting durable lifecycle state.
    pub state: super::DurableTaskState,
    /// Current generation after the transition.
    pub generation: u64,
}
