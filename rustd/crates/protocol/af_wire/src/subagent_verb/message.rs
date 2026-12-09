//! Wire types for `POST /v1/runners/me/runs/{run_id}/subagents/messages`.

use std::borrow::Cow;

use af_validate::nul_free;
use garde::Validate;
use serde::{Deserialize, Serialize};

use super::{SUBAGENT_MESSAGE_MAX_BYTES, SUBAGENT_OPERATION_ID_MAX_BYTES};

/// `POST /v1/runners/me/runs/{run_id}/subagents/messages` request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct SubagentMessageRequest<'a> {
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
    /// Target lane identifier (parent, child, or peer in the same conversation tree).
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_OPERATION_ID_MAX_BYTES), custom(nul_free))]
    pub recipient_lane_id: Cow<'a, str>,
    /// Message text delivered to the target lane's inbox.
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = SUBAGENT_MESSAGE_MAX_BYTES), custom(nul_free))]
    pub message: Cow<'a, str>,
}

/// `202 Accepted` response from `POST /v1/runners/me/runs/{run_id}/subagents/messages`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentMessageResponse<'a> {
    /// Minted inbox message identifier.
    #[serde(borrow)]
    pub message_id: Cow<'a, str>,
    /// Target lane that received the message.
    #[serde(borrow)]
    pub recipient_lane_id: Cow<'a, str>,
    /// Routing direction (`parent_to_child`, `child_to_parent`, or `peer`).
    #[serde(borrow)]
    pub direction: Cow<'a, str>,
    /// Whether an idle recipient lane was immediately marked ready to wake.
    pub woke: bool,
}
