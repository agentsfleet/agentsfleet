//! Wire types for `POST /v1/runners/me/runs/{run_id}/subagent_roles`.

use std::borrow::Cow;

use af_validate::nul_free;
use garde::Validate;
use serde::{Deserialize, Serialize};

use super::{
    SUBAGENT_DESCRIPTION_MAX_BYTES, SUBAGENT_NAME_MAX_BYTES, SUBAGENT_OPERATION_ID_MAX_BYTES,
    SUBAGENT_SYSTEM_PROMPT_MAX_BYTES,
};

/// `POST /v1/runners/me/runs/{run_id}/subagent_roles` request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct SubagentDefineRequest<'a> {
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
    /// Unique role name within the root conversation.
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_NAME_MAX_BYTES), custom(nul_free))]
    pub name: Cow<'a, str>,
    /// Brief description of what this role does.
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_DESCRIPTION_MAX_BYTES), custom(nul_free))]
    pub description: Cow<'a, str>,
    /// System prompt bound to invocations of this role.
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_SYSTEM_PROMPT_MAX_BYTES), custom(nul_free))]
    pub system_prompt: Cow<'a, str>,
    /// Request write tools (strictly intersected with parent policy).
    #[serde(default)]
    #[garde(skip)]
    pub write_tools: bool,
    /// Request MCP tool access (strictly intersected with parent policy).
    #[serde(default)]
    #[garde(skip)]
    pub mcp_tools: bool,
    /// Request nested subagent tools (strictly intersected with parent policy).
    #[serde(default)]
    #[garde(skip)]
    pub subagent_tools: bool,
}

/// `201 Created` response from `POST /v1/runners/me/runs/{run_id}/subagent_roles`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentDefineResponse<'a> {
    /// Stored role definition `UUIDv7`.
    #[serde(borrow)]
    pub role_id: Cow<'a, str>,
    /// Registered role name.
    #[serde(borrow)]
    pub name: Cow<'a, str>,
    /// Effective write capability flag.
    pub write_tools: bool,
    /// Effective MCP capability flag.
    pub mcp_tools: bool,
    /// Effective nested subagent capability flag.
    pub subagent_tools: bool,
}
