//! Async cross-turn subagent tools over an embedder-provided [`SubagentBackend`].
//!
//! Unlike the standalone in-process [`crate::agents::Agents`] runtime, these
//! four tools delegate role definition, subagent spawning, inter-lane messaging,
//! listing, and recursive termination to a pluggable backend so embedders can
//! back subagents with durable independent lanes and isolated sandboxes while
//! keeping `guffbolt` free of workspace dependencies.

mod define;
mod invoke;
mod manage;
mod message;

use std::fmt;
use std::pin::Pin;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tool::ToolOutput;
use crate::tools::Refusal;
use crate::transcript::CallRef;

pub use self::define::{DefineSubagent, DefineSubagentArguments};
pub use self::invoke::{InvokeSubagent, InvokeSubagentArguments};
pub use self::manage::{ManageSubagents, ManageSubagentsAction, ManageSubagentsArguments};
pub use self::message::{SendMessage, SendMessageArguments};

/// Every async subagent tool name offered over [`SubagentBackend`].
pub const SUBAGENT_TOOLS: [&str; 4] = [
    DefineSubagent::NAME,
    InvokeSubagent::NAME,
    SendMessage::NAME,
    ManageSubagents::NAME,
];

/// Fallback text when a backend returns an empty success string.
pub(super) const DONE: &str = "done";

/// One async subagent backend call's future.
pub type SubagentFuture<'a> = Pin<Box<dyn Future<Output = Result<String, Refusal>> + Send + 'a>>;

/// Workspace isolation mode for a spawned subagent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubagentWorkspaceMode {
    /// Clones the parent's latest committed checkpoint with discarded edits and read-only repository access.
    #[default]
    Inherit,
    /// Clones onto a dedicated branch and hands back a diff overlay to the parent on settle.
    Share,
    /// Keeps an independent branch and checkpoint lineage.
    Branch,
}

impl SubagentWorkspaceMode {
    /// Wire spelling of this isolation mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Share => "share",
            Self::Branch => "branch",
        }
    }
}

/// Request to register a reusable custom subagent role on the current conversation tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefineSubagentRequest<'a> {
    /// Unique role name within the root conversation.
    pub name: &'a str,
    /// Concise description of what this role does and when to invoke it.
    pub description: &'a str,
    /// System prompt instructions bound to invocations of this role.
    pub system_prompt: &'a str,
}

/// Request to launch an asynchronous subagent lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvokeSubagentRequest<'a> {
    /// The saved role to start from, as `define_subagent` named it, if any.
    pub type_name: Option<&'a str>,
    /// Short per-invocation label identifying this worker (e.g. `Auth Refactor`).
    pub role: &'a str,
    /// Clear task prompt including what to return.
    pub prompt: &'a str,
    /// Optional model override (must be permitted by parent policy).
    pub model: Option<&'a str>,
    /// Workspace isolation mode (`inherit`, `share`, or `branch`).
    pub workspace: SubagentWorkspaceMode,
}

/// Request to send an asynchronous message to a parent, child, or peer subagent lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendMessageRequest<'a> {
    /// Recipient conversation identifier previously returned by `invoke_subagent`,
    /// `manage_subagents(action: "list")`, or a received subagent message.
    pub recipient: &'a str,
    /// Message content to deliver to the recipient's inbox.
    pub message: &'a str,
}

/// Embedder-provided backend powering `define_subagent`, `invoke_subagent`,
/// `send_message`, and `manage_subagents`.
///
/// Mutating methods receive [`CallRef`] so embedders can derive deterministic
/// idempotency keys (`operation_id`) across retries.
pub trait SubagentBackend: Send + Sync + fmt::Debug {
    /// Registers a reusable custom role scoped to the current root lane.
    fn define<'a>(
        &'a self,
        call: &'a CallRef,
        request: DefineSubagentRequest<'a>,
    ) -> SubagentFuture<'a>;

    /// Launches a new asynchronous subagent lane and returns its identifier immediately.
    fn invoke<'a>(
        &'a self,
        call: &'a CallRef,
        request: InvokeSubagentRequest<'a>,
    ) -> SubagentFuture<'a>;

    /// Sends a message to a parent, child, or peer subagent lane, waking it if idle.
    fn send_message<'a>(
        &'a self,
        call: &'a CallRef,
        request: SendMessageRequest<'a>,
    ) -> SubagentFuture<'a>;

    /// Lists direct and descendant subagents with their live statuses and
    /// identifiers: the first page, or the one after `starting_after`, a cursor
    /// an earlier page named.
    fn list<'a>(&'a self, starting_after: Option<&'a str>) -> SubagentFuture<'a>;

    /// Terminates the named subagent conversation IDs and all their descendants.
    fn kill<'a>(&'a self, call: &'a CallRef, conversation_ids: &'a [String]) -> SubagentFuture<'a>;

    /// Terminates every open subagent descendant under the current lane.
    fn kill_all<'a>(&'a self, call: &'a CallRef) -> SubagentFuture<'a>;
}

/// Whether `value`, already trimmed, says something a backend can store. How
/// long it may be is the backend's to say.
fn is_text(value: &str) -> bool {
    !value.is_empty() && !value.contains('\0')
}

/// Formats a backend reply into a [`ToolOutput`].
pub(super) fn answered(reply: Result<String, Refusal>) -> ToolOutput {
    match reply {
        Ok(text) if text.is_empty() => ToolOutput::succeeded(DONE),
        Ok(text) => ToolOutput::succeeded(text),
        Err(refusal) => refusal.into(),
    }
}

use crate::tools::Handler as _;
