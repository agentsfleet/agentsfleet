//! A fleet's turn and the history it carries.

use crate::{
    policy::ExecutionPolicy,
    tool_detail::ItemStatus,
    turn::{TurnEnvelope, TurnKind},
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// A finished run that left no reply.
pub const ANSWER_NONE: &str = "[no reply]";
/// What opens a failed run's answer; the run's failure label follows it.
pub const ANSWER_FAILED: &str = "[the run failed: ";
/// What closes a failed run's answer.
pub const ANSWER_FAILED_END: &str = "]";

/// One uploaded file descriptor delivered on a run payload or history turn.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunUpload {
    /// Minted upload identifier.
    pub id: String,
    /// Original caller-supplied file name; omitted when unnamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Server-verified media type (RFC 9110).
    pub media_type: String,
    /// Exact stored byte length.
    pub size_bytes: u64,
    /// Lowercase hex SHA-256 digest of the stored bytes.
    pub sha256: String,
    /// Time-bounded signed HTTPS download URL; omitted when link signing failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One earlier exchange in the conversation: what was asked, the tool calls
/// its run made, and what the fleet answered.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn<'a> {
    /// The turn's place in its thread (`loops.done_turns.sequence`). A saved
    /// summary's watermark counts in it, and a run skips the turns a loaded
    /// summary covers.
    pub sequence: u64,
    /// Who or what produced this turn, as stored on the thread.
    #[serde(borrow, default)]
    pub actor: Cow<'a, str>,
    /// How the turn entered the system. Earlier assignments may omit this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_type: Option<TurnKind>,
    /// The turn's message, as `turn::message_of` reads it.
    #[serde(borrow)]
    pub message: Cow<'a, str>,
    /// Files that accompanied the person's message, delivered for sandbox placement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uploads: Vec<RunUpload>,
    /// Every tool call the turn's run made, in the order it made them, as
    /// `loops.items` keeps them; empty for a turn that called none. A task's
    /// turn carries none, since its calls are the task's own work.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<EarlierCall<'a>>,
    /// The fleet's answer, or the fixed text a reply-less or failed run reads as.
    #[serde(borrow)]
    pub answer: Cow<'a, str>,
    /// The task whose run this turn was; absent for the fleet's own turns.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskLabel<'a>>,
}

/// The task a turn of the fleet's thread was run for, so the chat reads that
/// turn's answer as the task's and not its own.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLabel<'a> {
    /// The task's id.
    #[serde(borrow)]
    pub durable_task_id: Cow<'a, str>,
    /// The task's title.
    #[serde(borrow)]
    pub title: Cow<'a, str>,
}

/// One tool call an earlier turn's run made: what it called, with what, and
/// what came back, as the model read it then.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierCall<'a> {
    /// The call's `{fence}:{n}` identifier, as the thread names it.
    #[serde(borrow)]
    pub call_id: Cow<'a, str>,
    /// The tool it called.
    #[serde(borrow)]
    pub tool: Cow<'a, str>,
    /// Every argument the call was made with, secret values masked.
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub arguments: serde_json::Map<String, serde_json::Value>,
    /// What the call returned, secret values masked.
    #[serde(borrow)]
    pub output: Cow<'a, str>,
    /// How it ended.
    pub status: ItemStatus,
}

/// One enabled workspace MCP server summarized for prompt context (public names only).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCapability<'a> {
    /// Workspace-unique lowercase slug (`mcp__<slug>__*`).
    #[serde(borrow)]
    pub slug: Cow<'a, str>,
    /// Human-readable server display name.
    #[serde(borrow)]
    pub display_name: Cow<'a, str>,
}

/// One sign-in available to a run (a connected app or a host-bound custom
/// secret), summarized as its display name and canonical destination hosts.
/// Never carries secret bytes.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInSummary<'a> {
    /// Human-readable display name (app display name or vault secret name).
    #[serde(borrow)]
    pub name: Cow<'a, str>,
    /// Canonical destination hosts this sign-in authenticates requests to.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<Cow<'a, str>>,
}

/// Public, non-secret inventory of what a fleet's workspace already has connected.
///
/// Carries sign-in display names with their canonical hosts and MCP slugs/names
/// ONLY — never secret bytes, tokens, or URLs.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCapabilities<'a> {
    /// Connected apps and host-bound custom secrets the egress guard can attach
    /// under this fleet's egress posture.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub sign_ins: Vec<SignInSummary<'a>>,
    /// Enabled remote HTTPS MCP servers in this workspace.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<McpCapability<'a>>,
}

impl WorkspaceCapabilities<'_> {
    /// Whether the workspace has zero usable sign-ins and zero MCP servers.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.sign_ins.is_empty() && self.mcp_servers.is_empty()
    }
}

/// Work assigned to a runner. Return its `fencing_token` with updates; the server rejects
/// older tokens after reassignment.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunPayload<'a> {
    /// Identifier for this run.
    #[serde(borrow)]
    pub run_id: Cow<'a, str>,
    /// Monotonic guard a report must echo.
    pub fencing_token: u64,
    /// The fleet's name, which the run's fixed prompt text introduces it by.
    #[serde(borrow)]
    pub name: Cow<'a, str>,
    /// Exact committed ordinary-turn state; private bytes require a fenced native read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_resume: Option<super::TurnResume>,
    /// Daemon-resolved root turn whose ordinary checkpoint this run saves and restores
    /// (`loops.root_asking_turn` across chained question continuations). Absent when
    /// equal to `event.turn_id` or on older frames.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_turn_id: Option<Cow<'a, str>>,
    /// The instant after which the turn becomes reassignable.
    #[serde(with = "crate::instant")]
    pub run_expires_at: jiff::Timestamp,
    /// The turn to run.
    #[serde(borrow)]
    pub event: TurnEnvelope<'a>,
    /// What the run is permitted to do.
    #[serde(borrow)]
    pub policy: ExecutionPolicy<'a>,
    /// Every finished earlier turn of the conversation, oldest first, ahead
    /// of this turn; empty unless the turn is a chat message. Only the run
    /// frame bounds it: an assignment that would not fit one drops its
    /// oldest turns.
    #[serde(borrow)]
    pub history: Vec<Turn<'a>>,
    /// The calls earlier runs of this turn finished before they died, oldest first.
    /// A resumed run reconciles them before it acts again. Empty for a turn's first run.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub finished_calls: Vec<EarlierCall<'a>>,
    /// True when the runner can reuse its latest parked sandbox for a new turn. Reassigned
    /// turns and expired or outdated sandboxes require a fresh sandbox.
    pub resume_park: bool,
    /// Whether the deployment resumes a dead run of an ordinary turn from its
    /// checkpoint. False, nothing reads an ordinary turn's save, so the
    /// runner takes none; a durable task saves either way.
    pub resume_from_checkpoint: bool,
    /// Reviewed runner decision selection frozen at issue; no provider key.
    /// Absent on hosts without an enabled reviewed selection.
    pub decision: Option<Box<crate::decision::DecisionAssignment>>,
    /// Native task ownership and saved recovery cursors, frozen at issuance.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub durable_task: Option<crate::durable_task::DurableTaskContext<'a>>,
    /// Server-resolved originating human turn and UTF-8 byte length that
    /// `task_start` binds by default when no explicit source turn is named.
    /// Resolved by the daemon across `resumes_turn_id` chains and Slack
    /// `human_message` payloads; absent when the run may not bind a task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_source: Option<super::TaskSource>,
    /// The fleet's unfinished tasks, newest first, so the run's model can name
    /// the one a person's message steers. Empty on a task-bound run, and on a
    /// run that is offered no task tools.
    #[serde(default)]
    pub unfinished_tasks: Vec<crate::durable_task::DurableTaskInputCandidate>,
    /// Recently finished durable tasks on this fleet whose workspace checkpoints
    /// are still readable within retention, newest first.
    // Retention horizon follows FS10.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completed_tasks: Vec<crate::durable_task::CompletedDurableTaskSummary>,
    /// The fleet's memory window, as `GET /v1/runners/me/runs/{run_id}/memory`
    /// returns it. A daemon that reads a report's `memory` sends it on every
    /// run, an empty window included. It is absent when the read failed; the
    /// runner then reads memory itself.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<crate::memory::MemoryLoadResponse<'a>>,
    /// Saved chat compaction summary, sent inline on chat runs so the runner skips
    /// `ContextLoad`. Absent on task runs or read failures, where the runner falls back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<crate::context::ContextLoadResponse>,
    /// Whether a later message waited in the run's conversation when the
    /// daemon assigned it. False lets the run skip its first fold ask; a
    /// message that lands after the assignment folds on the ask after the answer.
    pub inputs_waiting: bool,
    /// Whose work this is: the fleet `event.fleet_id` names.
    #[serde(borrow)]
    pub owner: super::Owner<'a>,
    /// Subagent lane metadata when this run serves an async subagent lane.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<crate::subagent_verb::SubagentContext<'a>>,
    /// Settled `share`-mode child diff overlays queued for runner-mediated merge
    /// onto this parent's workspace before the turn begins.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub share_overlays: Vec<crate::subagent_verb::ShareOverlay<'a>>,
    /// Public names of apps, MCP servers, and vault secrets already
    /// available in this fleet's workspace (never secret values).
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub workspace_capabilities: Option<WorkspaceCapabilities<'a>>,
    /// Uploaded files attached to the current turn, with signed download links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uploads: Vec<RunUpload>,
}

impl RunPayload<'_> {
    /// The turn whose ordinary checkpoint this run saves and restores: the
    /// daemon-resolved root asking turn when supplied, otherwise the event's own
    /// checkpoint turn.
    #[must_use]
    pub fn checkpoint_turn_id(&self) -> Cow<'_, str> {
        self.checkpoint_turn_id
            .as_deref()
            .map_or_else(|| self.event.checkpoint_turn_id(), Cow::Borrowed)
    }
}
