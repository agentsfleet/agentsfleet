use std::borrow::Cow;

use af_wire::policy::{HttpEgress, McpServerPolicy};
use af_wire::run::{McpCapability, SignInSummary, WorkspaceCapabilities};
use afr_tools::catalog::{HTTP_REQUEST, REQUEST_ACCESS};

use super::prompt;
use crate::fixture::{payload, unbounded};

#[test]
fn should_render_signed_in_hosts_and_names() {
    let mut run = payload(&[], unbounded());
    run.workspace_capabilities = Some(WorkspaceCapabilities {
        sign_ins: vec![
            SignInSummary {
                name: Cow::Borrowed("grafana"),
                hosts: vec![Cow::Borrowed("randy.grafana.net")],
            },
            SignInSummary {
                name: Cow::Borrowed("GitHub"),
                hosts: vec![
                    Cow::Borrowed("uploads.github.com"),
                    Cow::Borrowed("api.github.com"),
                ],
            },
        ],
        mcp_servers: vec![McpCapability {
            slug: Cow::Borrowed("linear"),
            display_name: Cow::Borrowed("Linear MCP"),
        }],
    });

    let rendered = prompt(&run);

    assert!(rendered.instructions.contains("## Workspace integrations"));
    assert!(
        rendered.instructions.contains(
            "Signed in to: api.github.com (GitHub), randy.grafana.net (grafana), uploads.github.com (GitHub)"
        ),
        "{}",
        rendered.instructions
    );
    assert!(
        rendered
            .instructions
            .contains("MCP servers: Linear MCP (linear)")
    );
    assert!(
        !rendered.instructions.contains(crate::fixture::GITHUB_TOKEN),
        "secret token values must never appear in prompt"
    );
    assert!(
        !rendered.instructions.contains(crate::fixture::API_KEY),
        "provider api key must never appear in prompt"
    );
}

#[test]
fn tool_guidance_is_conditional_and_mcp_servers_are_never_duplicated() {
    let mut run = payload(&[], unbounded());
    run.policy.tools = vec![Cow::Borrowed("tool_search"), Cow::Borrowed("memory_recall")];
    run.policy.network_policy.package_manager_domains = true;
    run.policy.mcp_servers = vec![McpServerPolicy {
        slug: Cow::Borrowed("linear"),
        endpoint_url: Cow::Borrowed("https://mcp.linear.app/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    run.workspace_capabilities = Some(WorkspaceCapabilities {
        sign_ins: Vec::new(),
        mcp_servers: vec![McpCapability {
            slug: Cow::Borrowed("linear"),
            display_name: Cow::Borrowed("Linear MCP"),
        }],
    });

    let rendered = prompt(&run).instructions;
    assert!(rendered.contains("## Tool guidance"));
    assert!(rendered.contains("`tool_search`"));
    assert!(rendered.contains("`memory_recall`"));
    assert!(!rendered.contains("Prefer dedicated file, git, and search tools"));
    assert!(rendered.contains("Packages preset only"));
    assert_eq!(rendered.matches("MCP servers:").count(), 1);
    assert!(!rendered.contains("Connected MCP servers"));
}

#[test]
fn should_state_no_sign_ins_on_public_fleets_when_request_access_is_offered() {
    let expected = "## Workspace integrations\nSigned in to: none (no workspace secrets or connected apps are available on this turn; access can change between turns).";

    let mut run = payload(&[REQUEST_ACCESS.name()], unbounded());
    run.policy.network_policy.http_egress = HttpEgress::Public;
    let empty_caps = prompt(&run).instructions;
    assert!(empty_caps.contains(expected), "{empty_caps}");

    run.workspace_capabilities = Some(WorkspaceCapabilities {
        sign_ins: Vec::new(),
        mcp_servers: vec![McpCapability {
            slug: Cow::Borrowed("linear"),
            display_name: Cow::Borrowed("Linear MCP"),
        }],
    });
    let mcp_only = prompt(&run).instructions;
    assert!(mcp_only.contains(expected), "{mcp_only}");
    assert!(mcp_only.contains("MCP servers: Linear MCP (linear)"));
}

#[test]
fn should_omit_no_sign_ins_when_restricted_or_request_access_not_offered() {
    let mut no_tools = payload(&[], unbounded());
    no_tools.policy.network_policy.http_egress = HttpEgress::Public;
    assert!(
        !prompt(&no_tools)
            .instructions
            .contains("## Workspace integrations")
    );

    let mut other_tool = payload(&[HTTP_REQUEST.name()], unbounded());
    other_tool.policy.network_policy.http_egress = HttpEgress::Public;
    assert!(
        !prompt(&other_tool)
            .instructions
            .contains("## Workspace integrations")
    );

    let mut restricted_run = payload(&[REQUEST_ACCESS.name()], unbounded());
    restricted_run.policy.network_policy.http_egress = HttpEgress::Restricted;
    assert!(
        !prompt(&restricted_run)
            .instructions
            .contains("## Workspace integrations")
    );

    let mut active = payload(&[REQUEST_ACCESS.name()], unbounded());
    active.policy.network_policy.http_egress = HttpEgress::Public;
    active.workspace_capabilities = Some(WorkspaceCapabilities {
        sign_ins: vec![SignInSummary {
            name: Cow::Borrowed("grafana"),
            hosts: vec![Cow::Borrowed("randy.grafana.net")],
        }],
        mcp_servers: Vec::new(),
    });
    let active_sign_in = prompt(&active).instructions;
    assert!(active_sign_in.contains("Signed in to: randy.grafana.net (grafana)"));
    assert!(!active_sign_in.contains("Signed in to: none"));
}
