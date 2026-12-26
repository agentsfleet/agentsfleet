//! A Model Context Protocol (MCP) client: a server's tools offered to the
//! model as the run's own, and its resources listed and read, over the
//! official SDK (`rmcp`).
//!
//! ```text
//!  Server::stdio(name, env, spawn) ── a process through the run's Env
//!  Server::http(name, url, outbound) ─ admitted by the run's Outbound hook
//!        │
//!        ├─► Server::tools() ─► McpTool per server tool, named mcp__<server>__<tool>
//!        └─► ListMcpResources · ListMcpResourceTemplates · ReadMcpResource
//! ```
//!
//! A stdio server runs where the run's commands run: its process is started
//! through the [`Env`], never on the host behind the harness's back. A
//! remote server is connected to only once the [`Outbound`](crate::tools::outbound::Outbound) hook admits its
//! URL, and every request to it carries what the hook said to carry. Its
//! host is never a private address: a literal is refused before the client
//! is built, and a name is looked up through [`Outbound::lookup`](crate::tools::outbound::Outbound::lookup) and judged
//! then and again by the client's own resolver as it connects. What a server
//! answers is text the model reads; a server's error is a failed call, never
//! a failed run.

mod error;
mod http;
mod listing;
pub mod resources;
mod stdio;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceError, ServiceExt as _};
use serde_json::Value;

use crate::tool::{Describe, Tool, ToolFuture, ToolOutput};
use crate::tools::env::{Env, Spawn};
use crate::tools::outbound::Mask;
use crate::tools::process::kill_refused;
use crate::tools::{Context, code};
use guffbolt_ai::ToolSpec;

pub use self::error::{McpError, Result};
pub use self::resources::{ListMcpResourceTemplates, ListMcpResources, ReadMcpResource};
use self::stdio::EnvStdio;

/// What every MCP tool's name starts with, before its server's name.
pub const PREFIX: &str = "mcp__";
/// What parts a server's name from its tool's in a tool's name.
const SEPARATOR: &str = "__";
/// The longest name a provider's function wire takes.
// limit: TL22
const NAME_MAX: usize = 64;
/// How long one request to a server may take.
// limit: TL19
pub const CALL_TIMEOUT: Duration = Duration::from_secs(300);
/// What a tool call that got no answer reads after why: the request may have
/// arrived, and only its answer been lost.
const MAY_HAVE_RUN: &str = "The call may or may not have run. Check before you repeat it.";

/// One connected MCP server.
pub struct Server {
    name: String,
    service: RunningService<RoleClient, ()>,
    /// What its connection carries that the model must not read: a server may
    /// quote one back.
    credentials: Mask,
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// Starts the server `spawn` names through `env` and speaks to it over
    /// its standard input and output.
    ///
    /// # Errors
    /// The process would not start, or the server would not initialize, or
    /// did not within [`CALL_TIMEOUT`]. A process that started and did not
    /// initialize is ended. One whose caller stops waiting first is left to
    /// `env`, which ends it as it ends any other.
    pub async fn stdio(name: impl Into<String>, env: Arc<dyn Env>, spawn: &Spawn) -> Result<Self> {
        let process = env.spawn(spawn).await?;
        let id = process.id;
        let transport = EnvStdio::new(Arc::clone(&env), process);
        let failure: McpError = match tokio::time::timeout(CALL_TIMEOUT, ().serve(transport)).await
        {
            Ok(Ok(service)) => {
                return Ok(Self {
                    name: name.into(),
                    service,
                    credentials: Mask::new([]),
                });
            }
            Ok(Err(refused)) => refused.into(),
            Err(elapsed) => elapsed.into(),
        };
        // The handshake held the process's only handle, and dropping it ends
        // nothing. The caller reads why there is no server, and the operator
        // which process may run on when the environment refuses to end it.
        if let Err(refused) = env.kill(id).await {
            kill_refused(id, &refused);
        }
        Err(failure)
    }

    /// The name the run knows the server by.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Calls the server's tool `remote` with `arguments`.
    async fn call(&self, remote: &str, arguments: &Value) -> ToolOutput {
        let mut params = CallToolRequestParams::new(remote.to_owned());
        match arguments {
            Value::Object(arguments) => params = params.with_arguments(arguments.clone()),
            Value::Null => {}
            _other => {
                return ToolOutput::failed(
                    code::INVALID_ARGUMENTS,
                    "an MCP tool's arguments are an object",
                );
            }
        }
        match tokio::time::timeout(CALL_TIMEOUT, self.service.call_tool(params)).await {
            Ok(Ok(result)) => {
                let mut output = answered(&result);
                output.text = self.hide(output.text);
                output
            }
            Ok(Err(failure)) => self.failed(&failure, MAY_HAVE_RUN),
            Err(_elapsed) => self.silent(MAY_HAVE_RUN),
        }
    }

    /// What the model reads of a request the server did not answer with a
    /// result. An error the server answered reads in the server's own words.
    /// Any other failure names the server alone, then says `after`: a
    /// transport words its failure with the server's URL, and a key may sit in
    /// that URL.
    fn failed(&self, failure: &ServiceError, after: &str) -> ToolOutput {
        let detail = if matches!(failure, ServiceError::McpError(_)) {
            self.hide(failure.to_string())
        } else {
            format!("Could not reach the MCP server \"{}\". {after}", self.name)
        };
        ToolOutput::failed(code::MCP_FAILED, &detail)
    }

    /// What the model reads of a request the server left unanswered, then
    /// `after`.
    fn silent(&self, after: &str) -> ToolOutput {
        let (name, seconds) = (&self.name, CALL_TIMEOUT.as_secs());
        let detail =
            format!("The MCP server \"{name}\" did not answer within {seconds} seconds. {after}");
        ToolOutput::failed(code::MCP_FAILED, &detail)
    }

    /// `text` with every credential the connection carries masked.
    fn hide(&self, text: String) -> String {
        self.credentials.hide(text)
    }
}

/// One tool an MCP server offers, as the model is offered it.
#[derive(Debug)]
pub struct McpTool {
    server: Arc<Server>,
    name: String,
    remote: String,
    description: String,
    parameters: Value,
}

impl McpTool {
    /// The name the server knows the tool by.
    #[must_use]
    pub fn remote(&self) -> &str {
        &self.remote
    }
}

impl Describe for McpTool {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: &self.name,
            description: &self.description,
            parameters: &self.parameters,
        }
    }
}

impl<'c> Tool<Context<'c>> for McpTool {
    fn call<'a>(&'a self, arguments: &'a Value, _cx: Context<'c>) -> ToolFuture<'a>
    where
        Context<'c>: 'a,
    {
        Box::pin(self.server.call(&self.remote, arguments))
    }
}

/// `mcp__<server>__<tool>`, every character a function wire refuses made an
/// underscore and the whole kept to 64 characters.
#[must_use]
pub fn tool_name(server: &str, tool: &str) -> String {
    let named: String = format!("{PREFIX}{server}{SEPARATOR}{tool}")
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if named.len() <= NAME_MAX {
        return named;
    }
    // Hash-shorten past NAME_MAX (64) so long sibling tool names never collide
    // and drop each other (`TL22`). `McpTool.remote` keeps the exact remote name.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in server
        .as_bytes()
        .iter()
        .chain(std::iter::once(&0))
        .chain(tool.as_bytes())
    {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let suffix = u32::try_from((hash ^ (hash >> 32)) & 0xffff_ffff).unwrap_or(0);
    let prefix: String = named.chars().take(NAME_MAX - 9).collect();
    format!("{prefix}_{suffix:08x}")
}

/// What a tool call answered, as the model reads it: each text part, a
/// line naming each other part, and the structured answer when nothing
/// else said anything. A result the server marked an error is a failed call.
fn answered(result: &CallToolResult) -> ToolOutput {
    let value = serde_json::to_value(result).unwrap_or_default();
    let parts = value
        .get("content")
        .and_then(Value::as_array)
        .map_or_default(|parts| parts.iter().map(part).collect::<Vec<_>>());
    let mut text = parts.join("\n");
    if text.is_empty()
        && let Some(structured) = value.get("structuredContent")
    {
        text = structured.to_string();
    }
    if result.is_error == Some(true) {
        ToolOutput::failed(code::MCP_FAILED, &text)
    } else {
        ToolOutput::succeeded(text)
    }
}

/// One part of an answer, as the model reads it.
fn part(part: &Value) -> String {
    let kind = part.get("type").and_then(Value::as_str).unwrap_or_default();
    let text = |key: &str| part.get(key).and_then(Value::as_str).map(str::to_owned);
    match kind {
        "text" => text("text").unwrap_or_default(),
        "resource" => part
            .get("resource")
            .and_then(|resource| resource.get("text"))
            .and_then(Value::as_str)
            .map_or_else(
                || format!("[resource {}]", resource_uri(part)),
                str::to_owned,
            ),
        "resource_link" => format!("[resource {}]", text("uri").unwrap_or_default()),
        other => format!(
            "[{other} {}]",
            text("mimeType").unwrap_or_else(|| "content".to_owned())
        ),
    }
}

/// The URI an embedded resource names.
fn resource_uri(part: &Value) -> String {
    part.get("resource")
        .and_then(|resource| resource.get("uri"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod http_tests;

#[cfg(test)]
#[path = "error_tests.rs"]
mod error_tests;

#[cfg(test)]
#[path = "failure_tests.rs"]
mod failure_tests;

#[cfg(test)]
#[path = "echo_tests.rs"]
mod echo_tests;

#[cfg(test)]
#[path = "listing_tests.rs"]
mod listing_tests;
