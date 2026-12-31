//! Verifies `connect_servers` and `ScrubbedMcpTool::call` emit runner MCP
//! connect and tool-call latency observations on both `Ok` and `Failed` outcomes.
#![expect(
    clippy::unwrap_used,
    reason = "unit test fails loudly on unmet preconditions"
)]

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_observability::metrics::label::mcp::McpOutcome;
use af_observability::producers::mcp as mcp_metrics;
use af_wire::policy::McpServerPolicy;
use afr_guest_client::{AgentSlot, Unavailable};
use guffbolt::tools::{Context, ContextTool, outbound::Outbound};
use guffbolt::{CallRef, Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde_json::{Value, json};

use super::{McpConnectFuture, McpTransport};
use crate::backed::Backends;
use crate::catalog::TOOL_SEARCH;
use crate::runtime::{ToolContext, ToolErrorCode};
use crate::testing::RunFixture;

static CONNECT_OK: AtomicUsize = AtomicUsize::new(0);
static CONNECT_FAILED: AtomicUsize = AtomicUsize::new(0);
static CALL_OK: AtomicUsize = AtomicUsize::new(0);
static CALL_FAILED: AtomicUsize = AtomicUsize::new(0);

fn record_connect(outcome: McpOutcome, _elapsed: Duration) {
    match outcome {
        McpOutcome::Ok => CONNECT_OK.fetch_add(1, Ordering::SeqCst),
        McpOutcome::Failed => CONNECT_FAILED.fetch_add(1, Ordering::SeqCst),
    };
}

fn record_call(outcome: McpOutcome, _elapsed: Duration) {
    match outcome {
        McpOutcome::Ok => CALL_OK.fetch_add(1, Ordering::SeqCst),
        McpOutcome::Failed => CALL_FAILED.fetch_add(1, Ordering::SeqCst),
    };
}

#[derive(Debug)]
struct FixedTool {
    name: String,
    params: Value,
    output: ToolOutput,
}

impl Describe for FixedTool {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: &self.name,
            description: "Fixed MCP tool for latency metric tests",
            parameters: &self.params,
        }
    }
}

impl<'c> Tool<Context<'c>> for FixedTool {
    fn call<'a>(&'a self, _arguments: &'a Value, _cx: Context<'c>) -> ToolFuture<'a>
    where
        Context<'c>: 'a,
    {
        let output = self.output.clone();
        Box::pin(async move { output })
    }
}

#[derive(Debug)]
struct DualConnector;

impl McpTransport for DualConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        Box::pin(async move {
            if server.slug == "down" {
                return Err(crate::error::mcp_connect_timeout(
                    server.slug.as_ref(),
                    super::MCP_CONNECT_TIMEOUT,
                ));
            }
            Ok(vec![
                Box::new(FixedTool {
                    name: "mcp__up__ok".to_owned(),
                    params: json!({"type": "object"}),
                    output: ToolOutput::succeeded("ok"),
                }) as Box<ContextTool<'static>>,
                Box::new(FixedTool {
                    name: "mcp__up__fail".to_owned(),
                    params: json!({"type": "object"}),
                    output: ToolOutput::failed(ToolErrorCode::UpstreamStatus, "502"),
                }) as Box<ContextTool<'static>>,
            ])
        })
    }
}

fn policy(slug: &'static str) -> McpServerPolicy<'static> {
    McpServerPolicy {
        slug: Cow::Borrowed(slug),
        endpoint_url: Cow::Borrowed("https://mcp.example.com/rpc"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }
}

#[tokio::test]
async fn mcp_connect_and_call_emit_latency_observations() {
    let _ = mcp_metrics::route_connect(record_connect);
    let _ = mcp_metrics::route_call(record_call);
    let before = (
        CONNECT_OK.load(Ordering::SeqCst),
        CONNECT_FAILED.load(Ordering::SeqCst),
        CALL_OK.load(Ordering::SeqCst),
        CALL_FAILED.load(Ordering::SeqCst),
    );
    let servers = [policy("up"), policy("down")];
    let fixture = RunFixture::new();
    let run = fixture
        .run()
        .with_mcp_servers(&servers)
        .with_mcp_transport(&DualConnector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    built.ensure_mcp_connected().await;
    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-metrics".to_owned(),
    };
    let cx = || ToolContext {
        agent: None,
        run: &run,
        call_ref: &call_ref,
    };
    let connected = built.connected_mcp_tools();
    assert_eq!(connected.len(), 2);
    for tool in connected {
        let _ = tool.call(&json!({}), cx()).await;
    }

    assert!(CONNECT_OK.load(Ordering::SeqCst) > before.0);
    assert!(CONNECT_FAILED.load(Ordering::SeqCst) > before.1);
    assert!(CALL_OK.load(Ordering::SeqCst) > before.2);
    assert!(CALL_FAILED.load(Ordering::SeqCst) > before.3);
}

#[derive(Debug)]
struct FailingStatusConnector {
    status_url: String,
}

impl McpTransport for FailingStatusConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        let url = self.status_url.clone();
        Box::pin(async move {
            if server.slug == "slow" {
                return Err(crate::error::mcp_connect_timeout(
                    server.slug.as_ref(),
                    super::MCP_CONNECT_TIMEOUT,
                ));
            }
            #[expect(
                clippy::disallowed_methods,
                reason = "loopback test fixture producing a real reqwest HTTP 401 status error"
            )]
            let err = reqwest::Client::new()
                .get(url)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap_err();
            Err(crate::error::Error::from(
                guffbolt::tools::mcp::McpError::from(err),
            ))
        })
    }
}

async fn spawn_http_401_server() -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0_u8; 512];
            drop(stream.read(&mut buf).await);
            let resp = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n";
            drop(stream.write_all(resp).await);
        }
    });
    (addr, task)
}

#[tokio::test]
async fn connect_servers_logs_bounded_error_code_class_and_http_status() {
    let (addr, server) = spawn_http_401_server().await;
    let capture = af_core::test_util::trace::Capture::install();
    let connector = FailingStatusConnector {
        status_url: format!("http://{addr}/mcp"),
    };
    let servers = [policy("unauth"), policy("slow")];
    let fixture = RunFixture::new();
    let run = fixture
        .run()
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    Backends::new(&run, &slot, None)
        .tools_with_mcp(&[TOOL_SEARCH])
        .unwrap()
        .ensure_mcp_connected()
        .await;
    server.await.unwrap();

    let expected_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
    let events = capture.events();
    let unauth = events
        .iter()
        .find(|ev| ev.field("slug") == Some("unauth"))
        .unwrap();
    assert_eq!(unauth.field("event"), Some("mcp_server_connect_failed"));
    assert_eq!(unauth.field("error_code"), Some(expected_code));
    assert_eq!(unauth.field("error_class"), Some("http_client"));
    assert_eq!(unauth.field("http_status"), Some("401"));

    let timed_out = events
        .iter()
        .find(|ev| ev.field("slug") == Some("slow"))
        .unwrap();
    assert_eq!(timed_out.field("event"), Some("mcp_server_connect_failed"));
    assert_eq!(timed_out.field("error_code"), Some(expected_code));
    assert_eq!(timed_out.field("error_class"), Some("connect_timeout"));
    assert_eq!(timed_out.field("http_status"), None);
}
