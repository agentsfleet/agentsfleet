//! Wire types for listing and recursively killing subagents.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::WorkspaceMode;

/// One subagent lane summary returned by runner and tenant list endpoints.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentSummary<'a> {
    /// Subagent lane identifier (`conversation_id`).
    #[serde(borrow)]
    pub conversation_id: Cow<'a, str>,
    /// Direct parent lane identifier.
    #[serde(borrow)]
    pub parent_lane_id: Cow<'a, str>,
    /// Per-invocation role label.
    #[serde(borrow)]
    pub role: Cow<'a, str>,
    /// Built-in or custom role definition name.
    #[serde(borrow)]
    pub type_name: Cow<'a, str>,
    /// Workspace isolation mode.
    pub workspace_mode: WorkspaceMode,
    /// Current lifecycle state (`idle`, `running`, `completed`, `failed`, `cancelled`).
    #[serde(borrow)]
    pub status: Cow<'a, str>,
    /// Optional model override.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub model_override: Option<Cow<'a, str>>,
    /// Creation instant.
    #[serde(with = "crate::instant")]
    pub created_at: jiff::Timestamp,
    /// Last update instant.
    #[serde(with = "crate::instant")]
    pub updated_at: jiff::Timestamp,
}

/// Response from `GET /v1/runners/me/runs/{run_id}/subagents` and
/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/subagents`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentListResponse<'a> {
    /// Subagent lanes in creation order.
    #[serde(borrow)]
    pub subagents: Vec<SubagentSummary<'a>>,
}

/// Response from `DELETE /v1/runners/me/runs/{run_id}/subagents/{child_id}` and
/// `DELETE /v1/runners/me/runs/{run_id}/subagents`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentKillResponse {
    /// Total number of subagent lanes cancelled (including recursive descendants).
    pub cancelled_count: u64,
    /// Identifiers of all subagent lanes cancelled by this operation.
    pub cancelled_ids: Vec<String>,
}
