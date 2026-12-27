//! Task reads expose confirmed work and its completion statements independently of chat.

use std::borrow::Cow;

use af_wire::durable_task::{DurableTaskContext, DurableTaskState};
use serde::{Deserialize, Serialize};

/// A bounded page of unfinished work belonging to one fleet.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTasksResponse<'a> {
    /// Newest work first; completed work remains available by its identity.
    #[serde(borrow)]
    pub items: Vec<DurableTaskSummary<'a>>,
    /// Opaque keyset boundary, absent when no later work exists.
    #[serde(borrow)]
    pub next_cursor: Option<Cow<'a, str>>,
}

/// Compact native state for the fleet's current-work panel.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskSummary<'a> {
    /// Stable objective identifier.
    #[serde(borrow)]
    pub id: Cow<'a, str>,
    /// User-facing work title.
    #[serde(borrow)]
    pub title: Cow<'a, str>,
    /// Confirmed durable lifecycle state.
    pub status: DurableTaskState,
    /// Monotonic native resource version.
    pub resource_version: u64,
    /// Current task ownership generation.
    pub generation: u64,
    /// Native creation instant.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
}

/// Task detail with its completion statements and cumulative progress.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskResponse<'a> {
    /// Current native dependency and saved check results; no remote refresh is implied.
    pub dependency: Option<af_wire::durable_task::DurableTaskDependency>,
    /// Latest publication receipt; only a confirmed receipt establishes a published head.
    pub publication: Option<af_wire::durable_task::DurableTaskEffect>,
    /// Strong version shared with the response header and conditional writes.
    #[serde(borrow)]
    pub etag: Cow<'a, str>,
    /// User-facing title.
    #[serde(borrow)]
    pub title: Cow<'a, str>,
    /// Version used by the strong resource tag.
    pub resource_version: u64,
    /// Accepted objective, completion statements, cursors and measured usage.
    #[serde(borrow)]
    pub context: DurableTaskContext<'a>,
}

/// Explicit human lifecycle control; completion requires native goal proof.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DurableTaskControlState {
    /// Stop new work while retaining progress.
    Paused,
    /// Resume paused or blocked work; the payer's balance is its only bound.
    Ready,
    /// Stop new work permanently, retaining uncertain effects for reconciliation.
    Cancelled,
}

/// A person's conditional lifecycle control, or their edit of the task's
/// completion statements.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate)]
#[serde(untagged, deny_unknown_fields)]
pub enum PatchDurableTaskRequest {
    /// Pause, resume or cancel without changing the accepted objective.
    Control {
        /// Requested native lifecycle state.
        #[garde(skip)]
        state: DurableTaskControlState,
        /// Generation from the task's current native context.
        #[garde(range(min = 1))]
        expected_generation: u64,
    },
    /// Replace the statements the task is judged done against.
    Statements {
        /// At least one statement, each with a unique id.
        #[garde(
            length(min = 1),
            dive,
            custom(af_wire::durable_task::unique_statement_ids)
        )]
        questions: Vec<af_wire::durable_task::DurableTaskStatement>,
        /// Generation read before the edit; a stale one is refused.
        #[garde(range(min = 1))]
        expected_generation: u64,
    },
}
