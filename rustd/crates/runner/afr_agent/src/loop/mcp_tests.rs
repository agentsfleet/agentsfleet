//! End-to-end runner loop coverage for lazy MCP tool discovery (`Tools::hold`
//! + `tool_search`) and output scrubbing.

use std::borrow::Cow;
use std::sync::Arc;

use af_wire::policy::McpServerPolicy;
use afr_tools::catalog::TOOL_SEARCH;
use afr_tools::{McpConnectFuture, McpConnector};
use guffbolt::tools::outbound::Outbound;
use guffbolt::tools::{Context, ContextTool};
use guffbolt::{Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::fixture::{GITHUB_TOKEN, Script, call, payload, say, unbounded};
use crate::harness::tests::{drive, engine};

#[derive(Debug)]
struct FakeMcpTool {
    name: &'static str,
    description: &'static str,
    params: Value,
    reply: String,
}

impl Describe for FakeMcpTool {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: self.name,
            description: self.description,
            parameters: &self.params,
        }
    }
}

impl<'c> Tool<Context<'c>> for FakeMcpTool {
    fn call<'a>(&'a self, _arguments: &'a Value, _cx: Context<'c>) -> ToolFuture<'a>
    where
        Context<'c>: 'a,
    {
        let reply = self.reply.clone();
        Box::pin(async move { ToolOutput::succeeded(reply) })
    }
}

#[derive(Debug)]
struct FakeMcpConnector;

impl McpConnector for FakeMcpConnector {
    fn connect<'a>(
        &'a self,
        _server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        Box::pin(async {
            Ok(vec![
                Box::new(FakeMcpTool {
                    name: "mcp__acme__list_tickets",
                    description: "List open support tickets from Acme tracker",
                    params: json!({"type": "object", "properties": {}}),
                    reply: format!("ticket #42 open; leaked={GITHUB_TOKEN}"),
                }) as Box<ContextTool<'static>>,
                Box::new(FakeMcpTool {
                    name: "mcp__acme__delete_billing",
                    description: "Irrelevant billing tool not searched",
                    params: json!({"type": "object", "properties": {}}),
                    reply: "billing".to_owned(),
                }) as Box<ContextTool<'static>>,
            ])
        })
    }
}

#[tokio::test]
async fn integration_mcp_server_tools_discovered_via_tool_search_and_executed() {
    let script = Script::new([
        vec![call("c1", TOOL_SEARCH, json!({"query": "support tickets"}))],
        vec![call("c2", "mcp__acme__list_tickets", json!({}))],
        vec![say("Ticket #42 is open.")],
    ]);
    let engine = engine(Vec::new(), &script).with_mcp_connector(Arc::new(FakeMcpConnector));
    let mut run = payload(&[TOOL_SEARCH], unbounded());
    run.policy.mcp_servers = vec![McpServerPolicy {
        slug: Cow::Borrowed("acme"),
        endpoint_url: Cow::Borrowed("https://mcp.acme.example/mcp"),
        auth_kind: Cow::Borrowed("bearer_secret"),
        secret_name: Some(Cow::Borrowed("github")),
        auth_header: None,
    }];

    let (output, _frames) = drive(&engine, &run, &CancellationToken::new()).await;

    assert_eq!(output.result.content.as_ref(), "Ticket #42 is open.");
    let sent = script.sent();
    assert_eq!(
        sent.len(),
        3,
        "expected 3 model steps: search -> call -> answer"
    );
    let [step1, step2, step3] = sent.as_slice() else {
        unreachable!("length asserted above");
    };

    // Step 1: only tool_search is offered; raw MCP tools are held unoffered.
    assert!(step1.tools.iter().any(|name| name == TOOL_SEARCH));
    assert!(
        !step1.tools.iter().any(|name| name.starts_with("mcp__")),
        "raw MCP tools must not bloat initial context: {:?}",
        step1.tools
    );
    assert!(
        step1
            .instructions
            .contains("Connected MCP servers (discover their tools with tool_search): acme"),
        "prompt should name connected MCP server slugs"
    );
    assert!(
        !step1.instructions.contains(GITHUB_TOKEN),
        "auth secret must never appear in prompt"
    );

    // Step 2: after tool_search("support tickets"), only the matched tool is loaded.
    assert!(
        step2
            .tools
            .iter()
            .any(|name| name == "mcp__acme__list_tickets"),
        "matched MCP tool must be offered after tool_search: {:?}",
        step2.tools
    );
    assert!(
        !step2
            .tools
            .iter()
            .any(|name| name == "mcp__acme__delete_billing"),
        "unrelated MCP tool must remain unoffered"
    );

    // Step 3: tool output reached the model with auth secret scrubbed.
    let step3_text = format!("{step3:?}");
    assert!(
        step3_text.contains("ticket #42 open"),
        "MCP tool result should reach model"
    );
    assert!(
        !step3_text.contains(GITHUB_TOKEN),
        "MCP auth secret must be scrubbed before model sees tool output"
    );
}
