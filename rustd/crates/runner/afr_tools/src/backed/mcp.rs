//! Workspace remote HTTPS MCP server connection, deferred tool loading, and
//! output secret scrubbing.

use std::borrow::Cow;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_observability::metrics::label::mcp::McpOutcome;
use af_observability::producers::mcp as mcp_metrics;
use af_observability::semconv::RUNNER_SCOPE_NAME;
use af_wire::policy::McpServerPolicy;
use guffbolt::tools::mcp::Server;
use guffbolt::tools::outbound::Outbound;
use guffbolt::tools::{Context, ContextTool};
use guffbolt::{Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde_json::Value;
use tracing::Instrument as _;

use crate::run::Run;
use crate::runtime::{RunTool, ToolContext};

/// Bounded startup timeout per workspace MCP server (`initialize` + `tools/list`).
pub const MCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Structured warning event emitted when a workspace MCP server fails to
/// connect or advertise tools at run start.
const EVENT_MCP_CONNECT_FAILED: &str = "mcp_server_connect_failed";
/// Structured info event emitted for each MCP tool invocation.
const EVENT_MCP_CALL: &str = "mcp_tool_call";

/// Result future returned by [`McpConnector::connect`].
pub type McpConnectFuture<'a> =
    Pin<Box<dyn Future<Output = crate::Result<Vec<Box<ContextTool<'static>>>>> + Send + 'a>>;

/// Connector seam for initializing one remote MCP server and discovering its tools.
///
/// Production runs use [`HttpMcpConnector`]; tests can inject a local fake
/// without weakening SSRF protection in `guffbolt::tools::mcp::Server::http`.
pub trait McpConnector: fmt::Debug + Send + Sync {
    /// Connects to `server` through `outbound` and returns its discovered tools.
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a>;
}

/// Production connector speaking Streamable HTTP MCP through `guffbolt`.
#[derive(Debug, Default, Clone, Copy)]
pub struct HttpMcpConnector;

/// Process-wide singleton of [`HttpMcpConnector`].
pub static HTTP_MCP_CONNECTOR: HttpMcpConnector = HttpMcpConnector;

impl HttpMcpConnector {
    async fn connect_with_timeout(
        server: &McpServerPolicy<'_>,
        outbound: &dyn Outbound,
        timeout: Duration,
    ) -> crate::Result<Vec<Box<ContextTool<'static>>>> {
        let fut = async {
            let connected =
                Server::http(server.slug.as_ref(), server.endpoint_url.as_ref(), outbound).await?;
            Self::list_tools(Arc::new(connected)).await
        };
        tokio::time::timeout(timeout, fut).await.map_or_else(
            |_elapsed| {
                Err(crate::error::mcp_connect_timeout(
                    server.slug.as_ref(),
                    timeout,
                ))
            },
            |res| res.map_err(crate::Error::from),
        )
    }

    async fn list_tools(
        server: Arc<Server>,
    ) -> guffbolt::tools::mcp::Result<Vec<Box<ContextTool<'static>>>> {
        let listed = server.tools().await?;
        Ok(listed
            .into_iter()
            .map(|tool| Box::new(tool) as Box<ContextTool<'static>>)
            .collect())
    }
}

impl McpConnector for HttpMcpConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        Box::pin(Self::connect_with_timeout(
            server,
            outbound,
            MCP_CONNECT_TIMEOUT,
        ))
    }
}

/// Connects every enabled workspace MCP server for `run`, wrapping each
/// discovered tool so outputs are scrubbed for static and minted secrets.
///
/// A failing or unreachable server is logged and skipped so the run still
/// proceeds with its remaining tools.
pub(crate) async fn connect_servers<'b>(
    run: &'b Run<'_>,
    outbound: &'b dyn Outbound,
) -> Vec<Box<RunTool<'b>>> {
    let mut held = Vec::new();
    for server in run.mcp_servers {
        let connect_started = Instant::now();
        let server_slug = server.slug.as_ref();
        let connect_span = tracing::info_span!(
            target: RUNNER_SCOPE_NAME,
            "mcp.connect",
            slug = server_slug,
        );
        match run
            .mcp_connector
            .connect(server, outbound)
            .instrument(connect_span)
            .await
        {
            Ok(tools) => {
                mcp_metrics::connect_observed(McpOutcome::Ok, connect_started.elapsed());
                register_safe_tools(run, server.slug.as_ref(), tools, &mut held).await;
            }
            Err(upstream) => {
                mcp_metrics::connect_observed(McpOutcome::Failed, connect_started.elapsed());
                let (run_id, slug, error_code) =
                    (run.run_id, server.slug.as_ref(), upstream.code().as_str());
                let (error_class, http_status) =
                    (upstream.mcp_error_class(), upstream.mcp_http_status());
                tracing::warn!(
                    event = EVENT_MCP_CONNECT_FAILED,
                    run_id,
                    slug,
                    error_code,
                    error_class,
                    http_status,
                );
            }
        }
    }
    held
}

async fn register_safe_tools<'b>(
    run: &'b Run<'_>,
    slug: &str,
    tools: Vec<Box<ContextTool<'static>>>,
    held: &mut Vec<Box<RunTool<'b>>>,
) {
    let mut guard = run.egress.lock().await;
    for tool in tools {
        let spec = tool.spec();
        let mut safe = |value: &str| matches!(guard.web_text(value), Ok(Cow::Borrowed(_)));
        if !safe(spec.name) || !safe(spec.description) || !safe_schema(spec.parameters, &mut safe) {
            let (run_id, error_code, event) = (
                run.run_id,
                af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
                "mcp_tool_dropped",
            );
            tracing::warn!(event, run_id, slug, error_code);
            continue;
        }
        held.push(Box::new(ScrubbedMcpTool {
            tool,
            slug: slug.to_owned(),
            run,
        }) as Box<RunTool<'b>>);
    }
}

// Check the decoded strings, including property names. Serializing first would
// escape quotes and newlines inside a credential before the matcher sees them.
fn safe_schema(value: &Value, safe: &mut impl FnMut(&str) -> bool) -> bool {
    match value {
        Value::String(text) => safe(text),
        Value::Array(items) => items.iter().all(|item| safe_schema(item, safe)),
        Value::Object(fields) => fields
            .iter()
            .all(|(key, item)| safe(key) && safe_schema(item, safe)),
        _ => true,
    }
}

/// Wraps one MCP tool so its returned text is scrubbed against both declared
/// static secrets (including the server's auth token) and minted run tokens,
/// and records per-call timing logs.
#[derive(Debug)]
struct ScrubbedMcpTool<'b, 'run> {
    tool: Box<ContextTool<'static>>,
    slug: String,
    run: &'b Run<'run>,
}

impl Describe for ScrubbedMcpTool<'_, '_> {
    fn guidance(&self) -> &'static str {
        self.tool.guidance()
    }

    fn spec(&self) -> ToolSpec<'_> {
        self.tool.spec()
    }
}

impl<'call, 'run> Tool<ToolContext<'call, 'run>> for ScrubbedMcpTool<'_, '_> {
    fn call<'a>(&'a self, arguments: &'a Value, cx: ToolContext<'call, 'run>) -> ToolFuture<'a>
    where
        ToolContext<'call, 'run>: 'a,
    {
        Box::pin(async move {
            let started = Instant::now();
            let context = Context {
                call_ref: cx.call_ref,
                run_id: cx.run.run_id,
                wake: None,
            };
            let slug = self.slug.as_str();
            let tool = self.tool.name();
            let call_span = tracing::info_span!(
                target: RUNNER_SCOPE_NAME,
                "mcp.tool_call",
                slug,
                tool,
            );
            let mut output = self
                .tool
                .call(arguments, context)
                .instrument(call_span)
                .await;
            scrub_output(self.run, &mut output).await;
            let elapsed = started.elapsed();
            let duration_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
            let (outcome, metric_outcome) = if output.error_code.is_some() {
                ("failed", McpOutcome::Failed)
            } else {
                ("ok", McpOutcome::Ok)
            };
            mcp_metrics::call_observed(metric_outcome, elapsed);
            let run_id = cx.run.run_id;
            tracing::info!(
                event = EVENT_MCP_CALL,
                run_id,
                slug,
                tool,
                duration_ms,
                outcome,
            );
            output
        })
    }
}

#[expect(
    clippy::unused_async,
    reason = "preserves call-site seam while masking lock-free via run.text_mask"
)]
async fn scrub_output(run: &Run<'_>, output: &mut ToolOutput) {
    if let Some(replacement) = scrubbed_replacement(run.text_mask.try_mask(&output.text).ok_or(()))
    {
        output.text = replacement;
    }
}

fn scrubbed_replacement<E>(result: Result<Cow<'_, str>, E>) -> Option<String> {
    match result {
        Ok(Cow::Owned(cleaned)) => Some(cleaned),
        Ok(Cow::Borrowed(_)) => None,
        Err(_err) => {
            Some("MCP output withheld because credential filtering was unavailable.".to_owned())
        }
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mcp_metrics_tests.rs"]
mod metrics_tests;
