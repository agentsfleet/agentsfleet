//! What a server lists, as the tools a model is offered.
//!
//! A tool the model could not call by name, or must not read, is left out and
//! logged, and the server's other tools stay: one bad entry in a listing never
//! costs a run the rest of it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::Value;

use super::{CALL_TIMEOUT, McpTool, Result, Server, tool_name};
use crate::tools::code;

/// A server's tools that would share one name, so none of them is offered.
const EVENT_NAME_SHARED: &str = "mcp_tools_share_name";
/// A tool whose own definition quotes the connection's credential.
const EVENT_TOOL_DROPPED: &str = "mcp_tool_dropped";
/// The longest name the protocol lets a server give a tool; a log line keeps
/// no more of a longer one.
const REMOTE_NAME_MAX: usize = 128;
/// How many of the names that clash a log line shows beside their count: a
/// server may list any number of them.
const REMOTES_SHOWN: usize = 3;

impl Server {
    /// Every tool the server offers, each named `mcp__<server>__<tool>`.
    ///
    /// Tools that [`tool_name`] gives one name are all left out, since a call
    /// by that name could mean any of them; a warning counts them and names the
    /// first few. A tool whose name, description or parameters quote a
    /// credential the connection carries is left out too. A tool the server
    /// lists twice is one tool.
    ///
    /// # Errors
    /// The server would not list its tools.
    pub async fn tools(self: &Arc<Self>) -> Result<Vec<McpTool>> {
        let listed = tokio::time::timeout(CALL_TIMEOUT, self.service.list_all_tools()).await??;
        let mut offered = Vec::with_capacity(listed.len());
        let mut sharing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for tool in listed {
            let tool = McpTool {
                server: Arc::clone(self),
                name: tool_name(&self.name, &tool.name),
                remote: tool.name.into_owned(),
                description: tool.description.map_or_default(String::from),
                parameters: Value::Object((*tool.input_schema).clone()),
            };
            if self.quoted_by(&tool) {
                dropped(&self.name);
                continue;
            }
            let named = sharing.entry(tool.name.clone()).or_default();
            named.insert(tool.remote.clone());
            offered.push(tool);
        }
        for (name, remotes) in sharing.iter().filter(|(_name, tools)| tools.len() > 1) {
            shared(&self.name, name, remotes);
        }
        // Each name is taken by its first tool, so the same tool listed again
        // finds it gone, and a name several tools share is taken by none.
        offered.retain(|tool| {
            let remotes = sharing.remove(&tool.name);
            remotes.is_some_and(|remotes| remotes.len() == 1)
        });
        Ok(offered)
    }

    /// Whether what `tool` says of itself quotes a credential.
    fn quoted_by(&self, tool: &McpTool) -> bool {
        self.quoted_in(&tool.remote)
            || self.quoted_in(&tool.description)
            || self.quoted_within(&tool.parameters)
    }

    /// Whether any text inside `value`, property names included, quotes a
    /// credential.
    fn quoted_within(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.quoted_in(text),
            Value::Array(items) => items.iter().any(|item| self.quoted_within(item)),
            Value::Object(fields) => fields
                .iter()
                .any(|(name, item)| self.quoted_in(name) || self.quoted_within(item)),
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
        }
    }

    /// Whether `text` quotes a credential.
    fn quoted_in(&self, text: &str) -> bool {
        self.hide(text.to_owned()) != text
    }
}

/// Logs that `server`'s tools `remotes` would all be offered as `name`: what
/// an operator renames to get them back.
fn shared(server: &str, name: &str, remotes: &BTreeSet<String>) {
    let cut = |remote: &String| remote.chars().take(REMOTE_NAME_MAX).collect::<String>();
    let shown = remotes.iter().take(REMOTES_SHOWN).map(cut);
    let tools = shown.collect::<Vec<_>>().join(", ");
    let (count, error_code) = (remotes.len(), code::MCP_FAILED.as_str());
    tracing::warn!(
        event = EVENT_NAME_SHARED,
        server,
        name,
        count,
        tools,
        error_code
    );
}

/// Logs that a tool of `server` was left out for quoting a credential. It is
/// not named, since its name may be what quotes it.
fn dropped(server: &str) {
    let error_code = code::MCP_FAILED.as_str();
    tracing::warn!(event = EVENT_TOOL_DROPPED, server, error_code);
}
