//! Structured prompt section assembly ordered from most-stable prefix
//! (fleet identity, role, offered-tool guidance, pinned standing memory) to
//! most-volatile per-turn tail (environment, apps, workspace checkouts,
//! repair branch, relevant recalled memory, current date).

use std::borrow::Cow;

use af_wire::policy::{HttpEgress, McpServerPolicy, NetworkPolicy};
use af_wire::run::WorkspaceCapabilities;

pub(super) const ENVIRONMENT: &str = "## Environment";
const TOOL_GUIDANCE: &str = "## Tool guidance";
const WORKSPACE_APPS: &str = "## Workspace apps";
const NO_SIGN_INS: &str = "Signed in to: none (no workspace secrets or connected apps are available on this turn; access can change between turns).";

/// Emits concise, generic guidance strictly for tools actually offered to this run.
pub(super) fn tool_guidance(tools: &[Cow<'_, str>]) -> Option<String> {
    let has = |name: &str| tools.iter().any(|tool| tool.as_ref() == name);
    let mut lines = Vec::new();
    if has("run_command") {
        lines.push(
            "- Prefer dedicated file, git, and search tools over shell commands when one covers the task. Once a check succeeds, report the evidence. For a running process, read its output or await its event. Printing a marker with echo cannot verify a process or file.",
        );
    }
    if has("tool_search") {
        lines.push(
            "- Discover connected remote MCP tools on demand with `tool_search` before assuming an app lacks a tool.",
        );
    }
    if has("memory_recall") {
        lines.push(
            "- Use `memory_recall` to look up prior facts, decisions, or shared team notes not already in context.",
        );
    }
    if lines.is_empty() {
        return None;
    }
    let mut block = String::from(TOOL_GUIDANCE);
    for line in lines {
        block.push('\n');
        block.push_str(line);
    }
    Some(block)
}

/// Renders the per-run runtime environment without duplicating MCP server listings.
pub(super) fn environment(network: NetworkPolicy, sandbox: bool, fresh_sandbox: bool) -> String {
    let network_line = match (network.http_egress, network.package_manager_domains) {
        (HttpEgress::Public, _) => "Network policy allows public web search.",
        (HttpEgress::Restricted, true) => {
            "Web search is off (Packages preset only). A person can turn on Public internet in Network."
        }
        (HttpEgress::Restricted, false) => {
            "Web search is off. A person can turn on Public internet in Network."
        }
    };
    let mut block = format!("{ENVIRONMENT}\n{network_line}");
    if sandbox {
        block.push_str("\nThe working directory is ");
        block.push_str(af_guest_wire::WORKSPACE_ROOT);
        block.push_str(
            ". Shell commands run through sh -c. Command sessions end with this run. \
             Check files before relying on earlier turns. Chat workspaces may reset even within \
             the idle window. Never recreate missing evidence and call it a successful readback.",
        );
        block.push_str(
            "\nAttached files are placed under .agentsfleet/uploads/. \
             Convert PDFs with `pdftotext` or render pages with `pdftoppm`, \
             and convert Office documents (.docx, .xlsx, .pptx) with `pandoc`.",
        );
        if fresh_sandbox {
            block.push_str(
                "\nA fresh sandbox was mounted for this turn; /workspace starts empty because \
                 idle sandboxes reset after parking. Store cross-turn state with `",
            );
            block.push_str(afr_tools::catalog::MEMORY_STORE.name());
            block.push_str("`.");
        }
    }
    block
}

fn sign_in_line(
    capabilities: Option<&WorkspaceCapabilities<'_>>,
    http_egress: HttpEgress,
    request_access: bool,
) -> Option<String> {
    let mut entries: Vec<(&str, &str)> = capabilities.map_or_default(|caps| {
        caps.sign_ins
            .iter()
            .flat_map(|sign_in| {
                sign_in
                    .hosts
                    .iter()
                    .map(move |host| (host.as_ref(), sign_in.name.as_ref()))
            })
            .collect()
    });
    entries.sort_unstable();
    if !entries.is_empty() {
        let formatted: Vec<String> = entries
            .into_iter()
            .map(|(host, name)| format!("{host} ({name})"))
            .collect();
        Some(format!("Signed in to: {}", formatted.join(", ")))
    } else if request_access && http_egress == HttpEgress::Public {
        Some(NO_SIGN_INS.to_owned())
    } else {
        None
    }
}

/// Renders reachable signed-in hosts (display name + canonical host) and
/// deduplicated MCP servers — never secret values.
pub(super) fn apps_block(
    capabilities: Option<&WorkspaceCapabilities<'_>>,
    mcp_servers: &[McpServerPolicy<'_>],
    http_egress: HttpEgress,
    request_access: bool,
) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(line) = sign_in_line(capabilities, http_egress, request_access) {
        lines.push(line);
    }
    if let Some(caps) = capabilities
        && !caps.mcp_servers.is_empty()
    {
        let servers: Vec<String> = caps
            .mcp_servers
            .iter()
            .map(|s| format!("{} ({})", s.display_name, s.slug))
            .collect();
        lines.push(format!("MCP servers: {}", servers.join(", ")));
    }
    if lines.iter().all(|l| !l.starts_with("MCP servers:")) && !mcp_servers.is_empty() {
        let slugs: Vec<&str> = mcp_servers.iter().map(|s| s.slug.as_ref()).collect();
        lines.push(format!("MCP servers: {}", slugs.join(", ")));
    }
    if lines.is_empty() {
        return None;
    }
    let mut out = String::from(WORKSPACE_APPS);
    for line in lines {
        out.push('\n');
        out.push_str(&line);
    }
    Some(out)
}
