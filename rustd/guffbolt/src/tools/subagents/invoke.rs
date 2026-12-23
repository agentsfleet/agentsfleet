//! `invoke_subagent`: launch an asynchronous cross-turn subagent lane.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{InvokeSubagentRequest, SubagentBackend, SubagentWorkspaceMode, answered};
use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, code};

const MAX_NAME_LEN: usize = 64;
const MAX_ROLE_LEN: usize = 128;
const MAX_PROMPT_LEN: usize = 32_768;
const MAX_MODEL_LEN: usize = 128;

const DETAIL_TYPE_NAME: &str = "type_name must be 1 to 64 non-empty characters with no NUL";
const DETAIL_ROLE: &str = "role must be 1 to 128 non-empty characters with no NUL";
const DETAIL_PROMPT: &str = "prompt must be 1 to 32768 non-empty characters with no NUL";
const DETAIL_MODEL: &str = "model must be 1 to 128 non-empty characters with no NUL";

/// Arguments accepted by `invoke_subagent`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvokeSubagentArguments {
    /// A role saved with `define_subagent`, whose prompt this subagent also receives.
    #[serde(default)]
    pub type_name: Option<String>,
    /// Distinct short label for this worker instance (e.g. `API Reviewer`).
    pub role: String,
    /// Complete task instructions including what the subagent should return.
    pub prompt: String,
    /// Optional model override permitted by the parent's policy.
    #[serde(default)]
    pub model: Option<String>,
    /// Workspace isolation mode: `inherit` (a clone whose changes are discarded, with read-only
    /// repository access), `share` (branch with diff handback on settle), or `branch`
    /// (independent branch and checkpoint lineage).
    #[serde(default)]
    pub workspace: SubagentWorkspaceMode,
}

backed! {
    /// Launches an asynchronous subagent on its own durable lane and returns immediately.
    InvokeSubagent over SubagentBackend
}

impl Handler for InvokeSubagent<'_> {
    const NAME: &'static str = "invoke_subagent";
    const DESCRIPTION: &'static str = "Launch an asynchronous subagent on its own isolated lane \
        and return its `conversation_id` immediately. The subagent pushes a message back when it \
        settles or blocks, so you do not need to poll. Use `workspace: \"share\"` for isolated \
        edits whose diff hands back on settle, `inherit` for work that changes nothing, or \
        `branch` for an independent lineage.";
    const GUIDANCE: &'static str = "After calling invoke_subagent, end your step to wait for the \
        child's pushed message instead of polling manage_subagents(action: \"list\"). Record the \
        exact conversation_id returned by invoke_subagent and never fabricate a conversation_id \
        that did not appear in a tool result. If a cap is reached, call manage_subagents(action: \
        \"list\") to inspect active children before retrying.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"role":"Schema Auditor","prompt":"List every table referencing orders.","workspace":"inherit"}"#,
        r#"{"role":"Parser Fix","prompt":"Fix the edge case in src/parser.rs and run tests.","workspace":"share"}"#,
    ];
    type Arguments = InvokeSubagentArguments;

    async fn run(&self, arguments: InvokeSubagentArguments, context: Context<'_>) -> ToolOutput {
        let type_name = arguments.type_name.as_deref().map(str::trim);
        if type_name.is_some_and(|name| {
            name.is_empty() || name.chars().count() > MAX_NAME_LEN || name.contains('\0')
        }) {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_TYPE_NAME);
        }
        let role = arguments.role.trim();
        if role.is_empty() || role.chars().count() > MAX_ROLE_LEN || role.contains('\0') {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_ROLE);
        }
        let prompt = arguments.prompt.trim();
        if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_LEN || prompt.contains('\0') {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_PROMPT);
        }
        let model = match arguments.model.as_deref() {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > MAX_MODEL_LEN
                    || trimmed.contains('\0')
                {
                    return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_MODEL);
                }
                Some(trimmed)
            }
            None => None,
        };
        let request = InvokeSubagentRequest {
            type_name,
            role,
            prompt,
            model,
            workspace: arguments.workspace,
        };
        answered(self.backend.invoke(context.call_ref, request).await)
    }
}
