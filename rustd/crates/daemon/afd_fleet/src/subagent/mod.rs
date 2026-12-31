//! Cross-turn asynchronous subagents backed by `loops.threads`, `loops.active_turns`, and
//! `loops.subagent_roles`.

mod define;
mod kill;
mod listing;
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
pub use self::kill::KillOutcome;
pub use self::listing::{SubagentReads, SubagentRow};
pub use self::message::{DeliveredMessage, SendSubagentMessage};
pub(crate) use self::overlays::decode_share_overlays;
pub use self::refusal::SubagentRefusal;
pub use self::rollup::{RollupOutcome, SettleNotice, SubagentBootFailure};
pub use self::spawn::{InvokeSubagent, SpawnedSubagent};
pub use self::tail::SettleTail;

/// Maximum nesting depth of cross-turn subagents (`root -> depth 1 -> depth 2`).
// limit: SA02
pub const MAX_SUBAGENT_DEPTH: u8 = 2;

/// Maximum concurrent open (`idle`, `assigning` or `running`) subagents per root conversation lane
/// across all nesting depths combined.
// limit: SA01
pub const MAX_OPEN_SUBAGENTS: usize = 8;

/// Maximum pending `share` overlays attached to one parent wakeup payload.
// limit: SA04
pub const MAX_SHARE_OVERLAYS: i64 = 32;

/// Total byte budget across all `share` overlay patches attached to one parent
/// wakeup payload so `Down::Run` stays well below `MESSAGE_BYTES_MAX` (32 MiB)
/// even after JSON escaping.
// limit: SA04
pub(crate) const SHARE_OVERLAYS_TOTAL_MAX_BYTES: usize = 8 * 1024 * 1024;

/// What a child lane with no stored label is called.
pub(crate) const UNLABELLED: &str = "subagent";

/// Immutable spawn-time subagent specification persisted in `loops.threads.subagent_spec`.
/// Contains only fields absent from `loops.threads` columns (`SQL-ONEFACT`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentSpec {
    /// The prompt of the saved role this child was started from, when it named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// The tools this child may be offered: its parent's, less the durable-task
    /// tools and, at the depth limit, the tools that start another subagent.
    pub allowed_tools: Vec<String>,
    /// Whether this child reads the connected repository without pushing: an
    /// `inherit` child, and every child below one.
    pub read_only: bool,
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
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(crate) created_at: Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(crate) updated_at: Timestamp,
}

impl RawSubagentRow {
    pub(crate) fn into_row(self) -> SubagentRow {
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
            role: self.role_name.unwrap_or_else(|| UNLABELLED.to_owned()),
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
            .unwrap_or_else(|| UNLABELLED.to_owned())
            .into(),
        workspace_mode,
        system_prompt: spec.system_prompt.clone().map(Into::into),
        parent_checkpoint_id: spec
            .parent_checkpoint_id
            .as_ref()
            .map(|id| id.as_str().to_owned().into()),
        share_branch: spec.share_branch.clone().map(Into::into),
    })
}

#[cfg(test)]
mod policy_tests;
