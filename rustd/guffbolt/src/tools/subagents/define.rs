//! `define_subagent`: register a reusable custom subagent role for this conversation.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{DefineSubagentRequest, SubagentBackend, answered};
use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, code};

const MAX_NAME_LEN: usize = 64;
const MAX_DESCRIPTION_LEN: usize = 512;
const MAX_PROMPT_LEN: usize = 16_384;

const DETAIL_NAME: &str = "name must be 1 to 64 non-empty characters with no NUL";
const DETAIL_DESCRIPTION: &str = "description must be 1 to 512 non-empty characters with no NUL";
const DETAIL_SYSTEM_PROMPT: &str =
    "system_prompt must be 1 to 16384 non-empty characters with no NUL";

/// Arguments accepted by `define_subagent`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefineSubagentArguments {
    /// Unique role name referenced later by `invoke_subagent.type_name`.
    pub name: String,
    /// Brief description of what this subagent role owns and when to invoke it.
    pub description: String,
    /// System prompt instructions bound to invocations of this role.
    pub system_prompt: String,
    /// Request write tools (`file_write`, `file_edit`, `apply_patch`, `run_command`);
    /// always intersected with the parent's policy.
    #[serde(default)]
    pub write_tools: bool,
    /// Request MCP tool access; always intersected with the parent's policy.
    #[serde(default)]
    pub mcp_tools: bool,
    /// Request permission for this role to spawn nested subagents (bounded by depth cap).
    #[serde(default)]
    pub subagent_tools: bool,
}

backed! {
    /// Registers a reusable custom subagent role scoped to the current conversation tree.
    DefineSubagent over SubagentBackend
}

impl Handler for DefineSubagent<'_> {
    const NAME: &'static str = "define_subagent";
    const DESCRIPTION: &'static str = "Define a reusable custom subagent role that can be invoked \
        with `invoke_subagent`. Requested capabilities (`write_tools`, `mcp_tools`, \
        `subagent_tools`) are strictly intersected with the parent's execution policy.";
    const GUIDANCE: &'static str = "Use built-in types (`research`, `coder`, `verifier`) when \
        sufficient; call define_subagent only when you need a reusable custom role prompt or \
        capability profile. Never escalate capabilities beyond your own policy.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"name":"sql_auditor","description":"Audits SQL schema migrations","system_prompt":"Review migrations for lock safety and missing indexes.","write_tools":false}"#,
    ];
    type Arguments = DefineSubagentArguments;

    async fn run(&self, arguments: DefineSubagentArguments, context: Context<'_>) -> ToolOutput {
        let name = arguments.name.trim();
        if name.is_empty() || name.len() > MAX_NAME_LEN || name.contains('\0') {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_NAME);
        }
        let description = arguments.description.trim();
        if description.is_empty()
            || description.len() > MAX_DESCRIPTION_LEN
            || description.contains('\0')
        {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_DESCRIPTION);
        }
        let system_prompt = arguments.system_prompt.trim();
        if system_prompt.is_empty()
            || system_prompt.len() > MAX_PROMPT_LEN
            || system_prompt.contains('\0')
        {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_SYSTEM_PROMPT);
        }
        let request = DefineSubagentRequest {
            name,
            description,
            system_prompt,
            write_tools: arguments.write_tools,
            mcp_tools: arguments.mcp_tools,
            subagent_tools: arguments.subagent_tools,
        };
        answered(self.backend.define(context.call_ref, request).await)
    }
}
