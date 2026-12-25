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
}

backed! {
    /// Registers a reusable custom subagent role scoped to the current conversation tree.
    DefineSubagent over SubagentBackend
}

impl Handler for DefineSubagent<'_> {
    const NAME: &'static str = "define_subagent";
    const DESCRIPTION: &'static str = "Save a reusable subagent role: a name and the prompt \
        every subagent started from it receives. Start one with `invoke_subagent` and \
        `type_name`.";
    const GUIDANCE: &'static str = "Call define_subagent only when several subagents need the \
        same standing instructions; for one subagent, put the instructions in its \
        `invoke_subagent` prompt.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"name":"sql_auditor","description":"Audits SQL schema migrations","system_prompt":"Review migrations for lock safety and missing indexes."}"#,
    ];
    type Arguments = DefineSubagentArguments;

    async fn run(&self, arguments: DefineSubagentArguments, context: Context<'_>) -> ToolOutput {
        let name = arguments.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_LEN || name.contains('\0') {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_NAME);
        }
        let description = arguments.description.trim();
        if description.is_empty()
            || description.chars().count() > MAX_DESCRIPTION_LEN
            || description.contains('\0')
        {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_DESCRIPTION);
        }
        let system_prompt = arguments.system_prompt.trim();
        if system_prompt.is_empty()
            || system_prompt.chars().count() > MAX_PROMPT_LEN
            || system_prompt.contains('\0')
        {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_SYSTEM_PROMPT);
        }
        let request = DefineSubagentRequest {
            name,
            description,
            system_prompt,
        };
        answered(self.backend.define(context.call_ref, request).await)
    }
}
