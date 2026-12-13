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

use super::{McpConnectFuture, McpConnector};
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

impl McpConnector for DualConnector {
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
        .with_mcp_connector(&DualConnector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).await.unwrap();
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
    let _ = built.held().first().unwrap().call(&json!({}), cx()).await;
    let _ = built.held().get(1).unwrap().call(&json!({}), cx()).await;

    assert!(CONNECT_OK.load(Ordering::SeqCst) > before.0);
    assert!(CONNECT_FAILED.load(Ordering::SeqCst) > before.1);
    assert!(CALL_OK.load(Ordering::SeqCst) > before.2);
    assert!(CALL_FAILED.load(Ordering::SeqCst) > before.3);
}
