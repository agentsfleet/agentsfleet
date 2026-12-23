//! `list_mcp_resources`, `list_mcp_resource_templates` and
//! `read_mcp_resource`: what the run's MCP servers hold besides tools.

use std::sync::Arc;

use futures_util::future::join_all;
use rmcp::model::{ReadResourceRequestParams, ResourceContents};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

use super::{CALL_TIMEOUT, Server};
use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, code};

/// What a listing over no resource reads back.
const NOTHING_LISTED: &str = "no server lists any";
/// What a listing or a read that got no answer reads after why.
const CHANGED_NOTHING: &str = "Nothing was changed, so you can try again.";
/// The arguments naming which servers to list.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Servers {
    /// The server to list, by name; every server when absent.
    #[serde(default)]
    server: Option<String>,
}

/// `read_mcp_resource`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Read {
    /// The server that holds the resource, by name.
    server: String,
    /// The resource's URI, as a listing named it.
    uri: String,
}

/// The run's servers, shared by the three resource tools.
type Shared = Arc<[Arc<Server>]>;

/// The servers `named` picks: the one so named, or every one.
fn picked<'s>(servers: &'s Shared, named: Option<&str>) -> Result<Vec<&'s Server>, ToolOutput> {
    named.map_or_else(
        || Ok(servers.iter().map(AsRef::as_ref).collect()),
        |name| one(servers, name).map(|server| vec![server]),
    )
}

/// The server named `name`.
fn one<'s>(servers: &'s Shared, name: &str) -> Result<&'s Server, ToolOutput> {
    servers
        .iter()
        .find(|server| server.name() == name)
        .map(AsRef::as_ref)
        .ok_or_else(|| not_found(name))
}

/// What a call naming no server of the run reads back.
fn not_found(name: &str) -> ToolOutput {
    ToolOutput::failed(
        code::MCP_SERVER_NOT_FOUND,
        &format!("{name} is not one of this run's MCP servers"),
    )
}

/// `item` as one JSON line, prefixed by its server.
fn line<T: Serialize>(server: &str, item: &T) -> String {
    let item = serde_json::to_value(item).unwrap_or_default();
    format!("{server}: {item}")
}

/// Lists the resources the run's MCP servers hold.
#[derive(Debug, Clone)]
pub struct ListMcpResources {
    servers: Shared,
}

/// Lists the resource templates the run's MCP servers offer.
#[derive(Debug, Clone)]
pub struct ListMcpResourceTemplates {
    servers: Shared,
}

/// Reads one resource an MCP server holds.
#[derive(Debug, Clone)]
pub struct ReadMcpResource {
    servers: Shared,
}

impl ListMcpResources {
    /// The tool over `servers`.
    #[must_use]
    pub fn new(servers: impl Into<Arc<[Arc<Server>]>>) -> Self {
        Self {
            servers: servers.into(),
        }
    }
}

impl ListMcpResourceTemplates {
    /// The tool over `servers`.
    #[must_use]
    pub fn new(servers: impl Into<Arc<[Arc<Server>]>>) -> Self {
        Self {
            servers: servers.into(),
        }
    }
}

impl ReadMcpResource {
    /// The tool over `servers`.
    #[must_use]
    pub fn new(servers: impl Into<Arc<[Arc<Server>]>>) -> Self {
        Self {
            servers: servers.into(),
        }
    }
}

/// What a listing over `servers` reads: each item one line, in the servers'
/// order, asked concurrently under [`CALL_TIMEOUT`].
///
/// A server that failed while another answered stands as one line naming it
/// and saying why, so one server's failure never hides what the others hold.
/// When none answered, the call fails as the first of them did.
async fn listing<'s, T, F, Fut>(servers: Vec<&'s Server>, fetch: F) -> ToolOutput
where
    T: Serialize,
    F: Fn(&'s Server) -> Fut,
    Fut: Future<Output = Result<Vec<T>, rmcp::ServiceError>>,
{
    let asked = servers.into_iter().map(|server| {
        let fut = fetch(server);
        async move {
            let answer = match tokio::time::timeout(CALL_TIMEOUT, fut).await {
                Ok(Ok(items)) => {
                    let lines = items.iter().map(|item| line(server.name(), item));
                    Ok(lines.map(|line| server.hide(line)).collect::<Vec<_>>())
                }
                Ok(Err(failure)) => Err(server.failed(&failure, CHANGED_NOTHING)),
                Err(_elapsed) => Err(server.silent(CHANGED_NOTHING)),
            };
            (server.name(), answer)
        }
    });
    let answers = join_all(asked).await;
    let answered = answers.iter().any(|(_name, answer)| answer.is_ok());
    let mut lines = Vec::new();
    for (name, answer) in answers {
        match answer {
            Ok(items) => lines.extend(items),
            Err(failed) if answered => lines.push(format!("{name}: {}", failed.text)),
            Err(failed) => return failed,
        }
    }
    if lines.is_empty() {
        return ToolOutput::succeeded(NOTHING_LISTED);
    }
    ToolOutput::succeeded(lines.join("\n"))
}

impl Handler for ListMcpResources {
    const NAME: &'static str = "list_mcp_resources";
    const DESCRIPTION: &'static str = "List the resources this run's MCP servers hold: each \
        one's server, URI, name and description. Read one with read_mcp_resource.";
    type Arguments = Servers;

    async fn run(&self, arguments: Servers, _context: Context<'_>) -> ToolOutput {
        let servers = match picked(&self.servers, arguments.server.as_deref()) {
            Ok(servers) => servers,
            Err(refused) => return refused,
        };
        listing(servers, |server| server.service.list_all_resources()).await
    }
}

impl Handler for ListMcpResourceTemplates {
    const NAME: &'static str = "list_mcp_resource_templates";
    const DESCRIPTION: &'static str = "List the resource templates this run's MCP servers \
        offer: each one's server, URI template, name and description.";
    type Arguments = Servers;

    async fn run(&self, arguments: Servers, _context: Context<'_>) -> ToolOutput {
        let servers = match picked(&self.servers, arguments.server.as_deref()) {
            Ok(servers) => servers,
            Err(refused) => return refused,
        };
        listing(servers, |server| {
            server.service.list_all_resource_templates()
        })
        .await
    }
}

impl Handler for ReadMcpResource {
    const NAME: &'static str = "read_mcp_resource";
    const DESCRIPTION: &'static str = "Read one resource an MCP server of this run holds, by \
        the server's name and the resource's URI, and read back its text.";
    type Arguments = Read;

    async fn run(&self, arguments: Read, _context: Context<'_>) -> ToolOutput {
        let server = match one(&self.servers, &arguments.server) {
            Ok(server) => server,
            Err(refused) => return refused,
        };
        let params = ReadResourceRequestParams::new(arguments.uri);
        match tokio::time::timeout(CALL_TIMEOUT, server.service.read_resource(params)).await {
            Ok(Ok(read)) => {
                let parts: Vec<String> = read.contents.iter().map(content).collect();
                ToolOutput::succeeded(server.hide(parts.join("\n")))
            }
            Ok(Err(failure)) => server.failed(&failure, CHANGED_NOTHING),
            Err(_elapsed) => server.silent(CHANGED_NOTHING),
        }
    }
}

/// One part of a read resource: its text, or a line naming its bytes.
fn content(part: &ResourceContents) -> String {
    match part {
        ResourceContents::TextResourceContents { text, .. } => text.clone(),
        ResourceContents::BlobResourceContents { uri, mime_type, .. } => {
            let kind = mime_type.as_deref().unwrap_or("bytes");
            format!("[{kind} {uri}]")
        }
        _ => String::new(),
    }
}
