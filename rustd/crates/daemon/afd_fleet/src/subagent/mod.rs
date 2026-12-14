//! Cross-turn asynchronous subagents backed by `loops.threads`, `loops.active_turns`, and
//! `loops.subagent_roles`.

mod define;
mod kill;
mod message;
mod overlays;
pub mod policy;
mod refusal;
mod rollup;
mod spawn;
pub(crate) mod sql;
mod tail;

use af_core::id::Uuid7;
use af_wire::subagent_verb::WorkspaceMode;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

pub use self::define::{DefinedRole, NewSubagentRole};
pub use self::kill::{KillOutcome, SubagentReads, SubagentRow};
pub use self::message::{DeliveredMessage, SendSubagentMessage};
pub use self::refusal::SubagentRefusal;
pub use self::rollup::{RollupOutcome, SettleNotice, SubagentBootFailure};
pub use self::spawn::{InvokeSubagent, SpawnedSubagent};
pub use self::tail::SettleTail;

/// Maximum nesting depth of cross-turn subagents (`root -> depth 1 -> depth 2`).
pub const MAX_SUBAGENT_DEPTH: u8 = 2;

/// Maximum concurrent open (`idle` or `running`) subagents per root conversation lane.
/// Bounded at 8 so worst-case depth-2 fan-out (`8^2 = 64`) fits one runner host's 64 worker slots.
pub const MAX_OPEN_SUBAGENTS: usize = 8;

/// Maximum tenant-listed subagents returned in a single read.
pub const MAX_LIST_SUBAGENTS: i64 = 256;

/// Maximum pending `share` overlays attached to one parent wakeup payload.
pub const MAX_SHARE_OVERLAYS: i64 = 32;

/// Immutable spawn-time subagent specification persisted in `loops.threads.subagent_spec`.
/// Contains only fields absent from `loops.threads` columns (`SQL-ONEFACT`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentSpec {
    /// Built-in (`research`, `coder`, `verifier`) or custom role name.
    pub type_name: String,
    /// System prompt bound to invocations of this subagent.
    pub system_prompt: String,
    /// Strictly intersected tool allowlist permitted for this child.
    pub allowed_tools: Vec<String>,
    /// Effective write capability flag after parent policy + workspace intersection.
    pub write_tools: bool,
    /// Effective MCP tool capability flag after parent policy intersection.
    pub mcp_tools: bool,
    /// Effective nested subagent capability flag after parent policy + depth intersection.
    pub subagent_tools: bool,
    /// Parent checkpoint captured at spawn time (`inherit`/`share`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_checkpoint_id: Option<Uuid7>,
    /// Dedicated child branch (`agentsfleet/subagent/<child_id>`) for `share` mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_branch: Option<String>,
    /// Owning root durable task identifier when spawned inside a durable task tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_durable_task_id: Option<Uuid7>,
}

/// Active runner attempt that must receive `Down::Cancel` after a kill or
/// exhaustion commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelTarget {
    /// Runner host currently executing the attempt.
    pub runner_id: Uuid7,
    /// Active attempt (`run_id`) to cancel immediately.
    pub run_id: Uuid7,
}

/// One thread's lineage resolved by walking `loops.threads.parent_thread_id` to its root.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct LaneLineage {
    pub(crate) id: Uuid7,
    pub(crate) root_thread_id: Uuid7,
    pub(crate) root_lane_type: String,
    pub(crate) depth: i16,
    pub(crate) parent_thread_id: Option<Uuid7>,
    pub(crate) fleet_id: Uuid7,
    pub(crate) workspace_id: Uuid7,
    pub(crate) role_name: Option<String>,
    pub(crate) workspace_mode: Option<String>,
    pub(crate) subagent_spec: Option<sqlx::types::Json<SubagentSpec>>,
}

impl LaneLineage {
    pub(crate) fn depth_u8(&self) -> u8 {
        u8::try_from(self.depth).unwrap_or(u8::MAX)
    }

    pub(crate) fn root_durable_task_id(&self) -> Option<Uuid7> {
        if let Some(spec) = self.subagent_spec.as_ref()
            && let Some(task_id) = &spec.0.root_durable_task_id
        {
            return Some(task_id.clone());
        }
        (self.root_lane_type == af_core::lane::lane_type::TASK).then(|| self.root_thread_id.clone())
    }
}

/// Raw database row returned by tree and fleet subagent listing queries.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct RawSubagentRow {
    pub(crate) id: Uuid7,
    pub(crate) parent_thread_id: Option<Uuid7>,
    pub(crate) role_name: Option<String>,
    pub(crate) model_override: Option<String>,
    pub(crate) workspace_mode: Option<String>,
    pub(crate) status: String,
    pub(crate) subagent_spec: Option<sqlx::types::Json<SubagentSpec>>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(crate) created_at: Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(crate) updated_at: Timestamp,
}

impl RawSubagentRow {
    pub(crate) fn into_row(self) -> SubagentRow {
        let type_name = self
            .subagent_spec
            .map_or_else(|| "research".to_owned(), |spec| spec.0.type_name);
        let workspace_mode = self
            .workspace_mode
            .as_deref()
            .and_then(WorkspaceMode::parse)
            .unwrap_or(WorkspaceMode::Inherit);
        let conversation_id = self.id;
        SubagentRow {
            parent_lane_id: self
                .parent_thread_id
                .unwrap_or_else(|| conversation_id.clone()),
            conversation_id,
            role: self.role_name.unwrap_or_else(|| type_name.clone()),
            type_name,
            workspace_mode,
            status: self.status,
            model_override: self.model_override,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// Builds the wire [`af_wire::subagent_verb::SubagentContext`] attached to a
/// subagent lane's [`af_wire::run::RunPayload`].
pub(crate) fn context_for_acquired(
    acquired: &crate::run::envelope::Acquired,
) -> Option<af_wire::subagent_verb::SubagentContext<'static>> {
    if !acquired.is_subagent() {
        return None;
    }
    let spec = acquired.subagent_spec.as_ref()?;
    let parent_lane_id = acquired.parent_lane_id.as_ref()?;
    let workspace_mode = acquired
        .workspace_mode
        .as_deref()
        .and_then(WorkspaceMode::parse)
        .unwrap_or(WorkspaceMode::Inherit);
    Some(af_wire::subagent_verb::SubagentContext {
        lane_id: acquired.lane_id.as_str().to_owned().into(),
        parent_lane_id: parent_lane_id.as_str().to_owned().into(),
        role: acquired
            .role_name
            .clone()
            .unwrap_or_else(|| spec.type_name.clone())
            .into(),
        type_name: spec.type_name.clone().into(),
        workspace_mode,
        system_prompt: spec.system_prompt.clone().into(),
        parent_checkpoint_id: spec
            .parent_checkpoint_id
            .as_ref()
            .map(|id| id.as_str().to_owned().into()),
        share_branch: spec.share_branch.clone().map(Into::into),
    })
}

#[cfg(test)]
mod policy_tests;
