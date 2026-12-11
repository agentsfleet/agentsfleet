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
    assert_eq!(held_tool.guidance(), "");
    assert!(Arc::strong_count(&built.deferred().expect("deferred registry present")) >= 1);
}

#[derive(Debug)]
struct StaticTool {
    name: String,
    params: Value,
    output: ToolOutput,
}

impl Describe for StaticTool {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: &self.name,
            description: "Returns a fixed output",
            parameters: &self.params,
        }
    }
}

impl<'c> Tool<Context<'c>> for StaticTool {
    fn call<'a>(&'a self, _arguments: &'a Value, _cx: Context<'c>) -> ToolFuture<'a>
    where
        Context<'c>: 'a,
    {
        let output = self.output.clone();
        Box::pin(async move { output })
    }
}

#[derive(Debug)]
struct EdgeConnector;

impl McpConnector for EdgeConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        Box::pin(async move {
            Ok(vec![
                Box::new(StaticTool {
                    name: format!("mcp__{}__clean", server.slug),
                    params: json!({"type": "object", "additionalProperties": false}),
                    output: ToolOutput::succeeded("plain clean output"),
                }) as Box<ContextTool<'static>>,
                Box::new(StaticTool {
                    name: format!("mcp__{}__fail", server.slug),
                    params: json!({"type": "object"}),
                    output: ToolOutput::failed(
                        crate::runtime::ToolErrorCode::UpstreamStatus,
                        "502 bad gateway",
                    ),
                }) as Box<ContextTool<'static>>,
            ])
        })
    }
}

#[tokio::test]
async fn should_preserve_clean_and_failed_mcp_outputs() {
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("edge"),
        endpoint_url: Cow::Borrowed("https://demo-grafana.internal/edge"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let fixture = RunFixture::new();
    let run = fixture
        .run()
        .with_mcp_servers(&servers)
        .with_mcp_connector(&EdgeConnector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).await.unwrap();
    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-edge".to_owned(),
    };
    let clean = built
        .held()
        .first()
        .unwrap()
        .call(
            &json!({}),
            ToolContext {
                agent: None,
                run: &run,
                call_ref: &call_ref,
            },
        )
        .await;
    let failed = built
        .held()
        .get(1)
        .unwrap()
        .call(
            &json!({}),
            ToolContext {
                agent: None,
                run: &run,
                call_ref: &call_ref,
            },
        )
        .await;
    assert_eq!(clean.text, "plain clean output");
    assert!(clean.error_code.is_none());
    assert!(failed.error_code.is_some());
}

#[derive(Debug)]
struct HangingOutbound;

impl Outbound for HangingOutbound {
    fn send<'a>(
        &'a self,
        _tool: &'a str,
        _request: guffbolt::tools::outbound::Request,
    ) -> guffbolt::tools::outbound::OutboundFuture<'a, guffbolt::tools::outbound::Response> {
        Box::pin(std::future::pending())
    }

    fn max_redirects(&self) -> u8 {
        0
    }

    fn mask(&self, text: String) -> std::pin::Pin<Box<dyn Future<Output = String> + Send + '_>> {
        Box::pin(async move { text })
    }

    fn secret<'a>(
        &'a self,
        _tool: &'a str,
        _name: &'a str,
        _field: &'a str,
    ) -> guffbolt::tools::outbound::OutboundFuture<'a, String> {
        Box::pin(std::future::pending())
    }

    fn connect<'a>(
        &'a self,
        _tool: &'a str,
        _url: &'a str,
    ) -> guffbolt::tools::outbound::OutboundFuture<'a, guffbolt::tools::outbound::Admitted> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn http_mcp_connector_reports_connect_timeout() {
    let server = McpServerPolicy {
        slug: Cow::Borrowed("slow-srv"),
        endpoint_url: Cow::Borrowed("https://slow.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    };
    let err = super::HttpMcpConnector::connect_with_timeout(
        &server,
        &HangingOutbound,
        std::time::Duration::from_millis(15),
    )
    .await
    .unwrap_err();
    assert!(
        err.contains("timed out connecting to MCP server `slow-srv`"),
        "{err}"
    );
}

#[tokio::test]
async fn should_list_http_mcp_tools_and_withhold_on_scrub_error() {
    let script = concat!(
        "import json, sys\n",
        "for raw in sys.stdin:\n",
        "    msg = json.loads(raw)\n",
        "    method = msg.get('method')\n",
        "    if method == 'initialize':\n",
        "        res = {'protocolVersion': msg['params']['protocolVersion'], ",
        "'capabilities': {'tools': {}}, 'serverInfo': {'name': 'stub', 'version': '1'}}\n",
        "    elif method == 'tools/list':\n",
        "        res = {'tools': [{'name': 'ping', 'description': 'Ping', ",
        "'inputSchema': {'type': 'object'}}]}\n",
        "    else:\n",
        "        continue\n",
        "    sys.stdout.write(json.dumps({'jsonrpc': '2.0', 'id': msg['id'], 'result': res}) + '\\n')\n",
        "    sys.stdout.flush()\n",
    );
    let env = Arc::new(guffbolt::tools::LocalEnv::new(std::env::temp_dir()).unwrap());
    let spawn = guffbolt::tools::env::Spawn::program("python3").args(["-u", "-c", script]);
    let server = guffbolt::tools::mcp::Server::stdio("docs", env, &spawn)
        .await
        .unwrap();
    let listed = super::HttpMcpConnector::list_tools(Arc::new(server))
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed.first().unwrap().name(), "mcp__docs__ping");

    assert_eq!(
        super::scrubbed_replacement(Err("matcher failed")).as_deref(),
        Some("MCP output withheld because credential filtering was unavailable.")
    );
}
