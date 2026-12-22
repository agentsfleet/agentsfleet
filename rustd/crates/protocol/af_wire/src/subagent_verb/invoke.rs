//! Wire types for `POST /v1/runners/me/runs/{run_id}/subagents`.

use std::borrow::Cow;

use af_validate::nul_free;
use garde::Validate;
use serde::{Deserialize, Serialize};

use super::{
    SUBAGENT_MESSAGE_MAX_BYTES, SUBAGENT_MODEL_MAX_BYTES, SUBAGENT_NAME_MAX_BYTES,
    SUBAGENT_OPERATION_ID_MAX_BYTES, SUBAGENT_ROLE_MAX_BYTES, WorkspaceMode,
};

/// `POST /v1/runners/me/runs/{run_id}/subagents` request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct SubagentInvokeRequest<'a> {
    /// Monotonic run fencing token.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Caller-supplied `UUIDv7` operation identifier for idempotent retries.
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_OPERATION_ID_MAX_BYTES), custom(nul_free))]
    pub operation_id: Cow<'a, str>,
    /// Tool call number within the fenced run.
    #[garde(skip)]
    pub call_number: u64,
    /// The saved role to start from, as `define_subagent` named it; none
    /// starts the child from the prompt alone.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(length(bytes, min = 1, max = SUBAGENT_NAME_MAX_BYTES), custom(nul_free)))]
    pub type_name: Option<Cow<'a, str>>,
    /// Distinct short per-invocation worker label.
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_ROLE_MAX_BYTES), custom(nul_free))]
    pub role: Cow<'a, str>,
    /// Initial task prompt queued into the child lane's inbox.
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_MESSAGE_MAX_BYTES), custom(nul_free))]
    pub prompt: Cow<'a, str>,
    /// Optional model override (must be allowed by the parent's policy).
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(length(bytes, min = 1, max = SUBAGENT_MODEL_MAX_BYTES), custom(nul_free)))]
    pub model: Option<Cow<'a, str>>,
    /// Workspace isolation mode (`inherit`, `share`, or `branch`).
    #[serde(default)]
    #[garde(skip)]
    pub workspace: WorkspaceMode,
}

/// `201 Created` response from `POST /v1/runners/me/runs/{run_id}/subagents`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentInvokeResponse<'a> {
    /// Minted child lane identifier (`conversation_id`).
    #[serde(borrow)]
    pub conversation_id: Cow<'a, str>,
    /// Per-invocation role label.
    #[serde(borrow)]
    pub role: Cow<'a, str>,
    /// Applied workspace isolation mode.
    pub workspace_mode: WorkspaceMode,
    /// Initial lifecycle state of the child lane.
    #[serde(borrow)]
    pub status: Cow<'a, str>,
}
