//! `manage_subagents`: list active subagents or terminate selected/all subagents.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{SubagentBackend, answered, is_text};
use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, code};

const DETAIL_IDS_REQUIRED: &str =
    "conversation_ids must name at least one subagent when action is kill";
const DETAIL_IDS_FORBIDDEN: &str = "conversation_ids is only accepted when action is kill";
const DETAIL_AFTER_FORBIDDEN: &str = "starting_after is only accepted when action is list";

/// Operation performed by `manage_subagents`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManageSubagentsAction {
    /// Report direct and descendant subagents with their identifiers and live states.
    List,
    /// Terminate the specified subagent lanes and all their descendants.
    Kill,
    /// Terminate every open descendant subagent lane.
    KillAll,
}

/// Arguments accepted by `manage_subagents`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManageSubagentsArguments {
    /// Action to perform: `list`, `kill`, or `kill_all`.
    pub action: ManageSubagentsAction,
    /// Subagent conversation identifiers to terminate (required only when `action` is `kill`).
    #[serde(default)]
    pub conversation_ids: Option<Vec<String>>,
    /// The `next_cursor` of an earlier `list`, to read the subagents after it (accepted only when
    /// `action` is `list`).
    #[serde(default)]
    pub starting_after: Option<String>,
}

backed! {
    /// Lists or recursively terminates asynchronous subagents under this lane.
    ManageSubagents over SubagentBackend
}

impl Handler for ManageSubagents<'_> {
    const NAME: &'static str = "manage_subagents";
    const DESCRIPTION: &'static str = "Manage subagents under this lane: `list` reports each \
        subagent's `conversation_id`, `role`, `workspace_mode`, and live state, newest first, a \
        page at a time: pass a page's `next_cursor` as `starting_after` for the rest; `kill` terminates \
        the specified `conversation_ids` and all their descendants; `kill_all` terminates all \
        descendant subagents.";
    const GUIDANCE: &'static str = "Do not poll manage_subagents(action: \"list\") in a loop while \
        waiting for subagents—end your step and let pushed subagent messages wake you. Call \
        manage_subagents(action: \"list\") only to inspect active IDs before sending a message, \
        recovering from a cap error, or choosing IDs to kill.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"action":"list"}"#,
        r#"{"action":"kill","conversation_ids":["0199f3c2-7a1b-7c3d-8e4f-0123456789ab"]}"#,
        r#"{"action":"kill_all"}"#,
    ];
    type Arguments = ManageSubagentsArguments;

    async fn run(&self, arguments: ManageSubagentsArguments, context: Context<'_>) -> ToolOutput {
        let is_list = arguments.action == ManageSubagentsAction::List;
        if !is_list && arguments.starting_after.is_some() {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_AFTER_FORBIDDEN);
        }
        match arguments.action {
            ManageSubagentsAction::List => {
                if arguments.conversation_ids.is_some() {
                    return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_IDS_FORBIDDEN);
                }
                let after = arguments.starting_after.as_deref();
                answered(self.backend.list(after).await)
            }
            ManageSubagentsAction::Kill => {
                let Some(ids) = arguments.conversation_ids else {
                    return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_IDS_REQUIRED);
                };
                if ids.is_empty() || ids.iter().any(|id| !is_text(id.trim())) {
                    return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_IDS_REQUIRED);
                }
                let trimmed: Vec<String> = ids.into_iter().map(|id| id.trim().to_owned()).collect();
                answered(self.backend.kill(context.call_ref, &trimmed).await)
            }
            ManageSubagentsAction::KillAll => {
                if arguments.conversation_ids.is_some() {
                    return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_IDS_FORBIDDEN);
                }
                answered(self.backend.kill_all(context.call_ref).await)
            }
        }
    }
}
