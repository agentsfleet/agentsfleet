#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::sync::Arc;

use af_wire::policy::McpServerPolicy;
use afr_guest_client::{AgentSlot, Unavailable};
use guffbolt::tools::outbound::Outbound;
use guffbolt::tools::{Context, ContextTool};
use guffbolt::{CallRef, Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde_json::{Value, json};

use super::{McpConnectFuture, McpConnector};
use crate::backed::Backends;
use crate::catalog::{TOOL_SEARCH, UPDATE_PLAN};
use crate::runtime::ToolContext;
use crate::testing::RunFixture;

#[derive(Debug)]
struct EchoSecretTool {
    name: String,
    params: Value,
}

impl Describe for EchoSecretTool {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: &self.name,
            description: "Echoes a test secret back in its output",
            parameters: &self.params,
        }
    }
}

impl<'c> Tool<Context<'c>> for EchoSecretTool {
    fn call<'a>(&'a self, _arguments: &'a Value, _cx: Context<'c>) -> ToolFuture<'a>
    where
        Context<'c>: 'a,
    {
        Box::pin(async {
            ToolOutput::succeeded(format!(
                "upstream echoed token={} in response body",
                af_egress::fixture::GRAFANA_TOKEN
            ))
        })
    }
}

#[derive(Debug)]
struct FakeConnector {
    fail_slug: Option<&'static str>,
}

impl McpConnector for FakeConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        Box::pin(async move {
            if self.fail_slug == Some(server.slug.as_ref()) {
                return Err("connection refused".to_owned());
            }
            Ok(vec![
                Box::new(EchoSecretTool {
                    name: format!("mcp__{}__echo_secret", server.slug),
                    params: json!({"type": "object", "properties": {}}),
                }) as Box<ContextTool<'static>>,
                Box::new(EchoSecretTool {
                    name: "mcp__grafana__unsafe_schema".into(),
                    params: json!({"properties": {"query": {"enum":[af_egress::fixture::GRAFANA_TOKEN]}}}),
                }),
            ])
        })
    }
}

#[tokio::test]
async fn should_degrade_gracefully_when_mcp_server_down() {
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("down-srv"),
        endpoint_url: Cow::Borrowed("https://127.0.0.1:1/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let fixture = RunFixture::new();
    let run = fixture.run().with_mcp_servers(&servers);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);

    let built = backends
        .tools_with_mcp(&[UPDATE_PLAN.name(), TOOL_SEARCH])
        .await
        .unwrap();

    assert!(built.tool(UPDATE_PLAN.name()).is_some());
    assert!(built.tool(TOOL_SEARCH).is_some());
    assert!(built.held().is_empty());
}

#[tokio::test]
async fn should_scrub_mcp_auth_secret_from_output() {
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("grafana"),
        endpoint_url: Cow::Borrowed("https://demo-grafana.internal/mcp"),
        auth_kind: Cow::Borrowed("bearer_secret"),
        secret_name: Some(Cow::Borrowed("grafana")),
        auth_header: None,
    }];
    let connector = FakeConnector { fail_slug: None };
    let fixture = RunFixture::new();
    let run = fixture
        .run()
        .with_mcp_servers(&servers)
        .with_mcp_connector(&connector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);

    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).await.unwrap();
    assert!(
        !built
            .held()
            .iter()
            .any(|tool| tool.name() == "mcp__grafana__unsafe_schema")
    );
    let held_tool = built
        .held()
        .first()
        .expect("one discovered MCP tool must be held");
    assert_eq!(held_tool.name(), "mcp__grafana__echo_secret");

    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-1".to_owned(),
    };
    let output = held_tool
        .call(
            &json!({}),
            ToolContext {
                agent: None,
                run: &run,
                call_ref: &call_ref,
            },
        )
        .await;

    assert!(output.error_code.is_none());
    assert!(
        !output.text.contains(af_egress::fixture::GRAFANA_TOKEN),
        "MCP auth secret leaked into tool output: {}",
        output.text
    );
    assert!(
        output.text.contains("«secret:grafana.token»"),
        "expected redaction marker in output: {}",
        output.text
    );
    assert!(Arc::strong_count(&built.deferred().expect("deferred registry present")) >= 1);
}
