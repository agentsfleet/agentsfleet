//! The runner's cross-turn async subagent verbs (`define_subagent`,
//! `invoke_subagent`, `send_message`, `manage_subagents`) and tenant read views.

mod define;
mod invoke;
mod manage;
mod message;

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

pub use self::define::{SubagentDefineRequest, SubagentDefineResponse};
pub use self::invoke::{SubagentInvokeRequest, SubagentInvokeResponse};
pub use self::manage::{SubagentKillResponse, SubagentListResponse, SubagentSummary};
pub use self::message::{SubagentMessageRequest, SubagentMessageResponse};

/// Query parameter carrying the run's fencing token on `GET`/`DELETE` subagent routes.
pub const QUERY_FENCING_TOKEN: &str = "fencing_token";

/// Maximum byte length of a subagent role or type name.
pub const SUBAGENT_NAME_MAX_BYTES: usize = 64;
/// Maximum byte length of a per-invocation role label.
pub const SUBAGENT_ROLE_MAX_BYTES: usize = 128;
/// Maximum byte length of a role description.
pub const SUBAGENT_DESCRIPTION_MAX_BYTES: usize = 512;
/// Maximum byte length of a role system prompt.
pub const SUBAGENT_SYSTEM_PROMPT_MAX_BYTES: usize = 16_384;
/// Maximum byte length of a subagent prompt or cross-lane message.
pub const SUBAGENT_MESSAGE_MAX_BYTES: usize = 32_768;
/// Maximum byte length of an optional model override.
pub const SUBAGENT_MODEL_MAX_BYTES: usize = 128;
/// Maximum byte length of a UUIDv7 operation identifier.
pub const SUBAGENT_OPERATION_ID_MAX_BYTES: usize = 64;

/// Workspace isolation mode chosen for a cross-turn async subagent.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceMode {
    /// Read-only clone of the parent's latest committed checkpoint (or repo head).
    #[default]
    Inherit,
    /// Isolated clone on `agentsfleet/subagent/<child_id>` whose diff overlay hands
    /// back to the parent on settle via runner-mediated checkpoint merge.
    Share,
    /// Independent branch and checkpoint lineage.
    Branch,
}

impl WorkspaceMode {
    /// Canonical wire and storage spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Share => "share",
            Self::Branch => "branch",
        }
    }

    /// Parses a stored or wire spelling.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "inherit" => Some(Self::Inherit),
            "share" => Some(Self::Share),
            "branch" => Some(Self::Branch),
            _ => None,
        }
    }
}

/// Diff overlay produced by a settled `share`-mode subagent for runner-mediated
/// merge onto the parent's workspace on wakeup.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareOverlay<'a> {
    /// Settled child lane identifier.
    #[serde(borrow)]
    pub child_lane_id: Cow<'a, str>,
    /// Per-invocation role label of the child that produced this overlay.
    #[serde(borrow)]
    pub role: Cow<'a, str>,
    /// Branch name (`agentsfleet/subagent/<child_id>`) where the child committed work.
    #[serde(borrow)]
    pub branch: Cow<'a, str>,
    /// Optional committed checkpoint identifier holding the child's tree snapshot.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<Cow<'a, str>>,
    /// Optional unified diff patch relative to the parent's base commit for fast
    /// cross-host runner-mediated merge.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub diff_patch: Option<Cow<'a, str>>,
}

/// Subagent execution context attached to a child lane's [`crate::run::RunPayload`].
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentContext<'a> {
    /// This subagent's own lane (`conversation_id`).
    #[serde(borrow)]
    pub lane_id: Cow<'a, str>,
    /// Direct parent lane identifier that spawned this subagent.
    #[serde(borrow)]
    pub parent_lane_id: Cow<'a, str>,
    /// Per-invocation role label.
    #[serde(borrow)]
    pub role: Cow<'a, str>,
    /// Resolved built-in (`research`, `coder`, `verifier`) or custom role type name.
    #[serde(borrow)]
    pub type_name: Cow<'a, str>,
    /// Workspace isolation mode for this subagent.
    pub workspace_mode: WorkspaceMode,
    /// System prompt instructions bound to this subagent role.
    #[serde(borrow)]
    pub system_prompt: Cow<'a, str>,
    /// Optional parent checkpoint identifier captured at spawn time (`inherit`/`share`).
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub parent_checkpoint_id: Option<Cow<'a, str>>,
    /// Dedicated branch name when `workspace_mode` is `share`.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub share_branch: Option<Cow<'a, str>>,
}
