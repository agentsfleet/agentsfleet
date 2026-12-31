#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::{borrow::Cow, sync::Arc};

use af_wire::policy::McpServerPolicy;
use afr_guest_client::{AgentSlot, Unavailable};
use guffbolt::tools::{
    Context, ContextTool,
    outbound::{Admitted, Outbound, OutboundFuture, Request, Response},
};
use guffbolt::{CallRef, Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde_json::{Value, json};

use super::{McpConnectFuture, McpTransport};
use crate::{
    backed::Backends,
    catalog::{TOOL_SEARCH, UPDATE_PLAN},
    runtime::ToolContext,
    testing::RunFixture,
};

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

impl McpTransport for FakeConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        Box::pin(async move {
            if self.fail_slug == Some(server.slug.as_ref()) {
                return Err(crate::error::mcp_connect_timeout(
                    server.slug.as_ref(),
                    super::MCP_CONNECT_TIMEOUT,
                ));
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
        .unwrap();

    assert!(built.tool(UPDATE_PLAN.name()).is_some());
    assert!(built.tool(TOOL_SEARCH).is_some());
    assert!(built.connected_mcp_tools().is_empty());
    built.ensure_mcp_connected().await;
    assert!(built.connected_mcp_tools().is_empty());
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
        .with_mcp_transport(&connector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);

    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    assert!(built.connected_mcp_tools().is_empty());
    built.ensure_mcp_connected().await;
    assert!(
        !built
            .connected_mcp_tools()
            .iter()
            .any(|tool| tool.name() == "mcp__grafana__unsafe_schema")
    );
    let held_tool = *built
        .connected_mcp_tools()
        .first()
        .expect("one discovered MCP tool must be connected");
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
    assert!(Arc::strong_count(&built.lazy_mcp().expect("lazy mcp registry present")) >= 1);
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

impl McpTransport for EdgeConnector {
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
        .with_mcp_transport(&EdgeConnector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    assert!(built.connected_mcp_tools().is_empty());
    built.ensure_mcp_connected().await;
    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-edge".to_owned(),
    };
    let clean = built
        .connected_mcp_tools()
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
        .connected_mcp_tools()
        .get(1)
        .expect("expected second MCP tool")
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
    fn send<'a>(&'a self, _: &'a str, _: Request) -> OutboundFuture<'a, Response> {
        Box::pin(std::future::pending())
    }
    fn max_redirects(&self) -> u8 {
        0
    }
    fn mask(&self, text: String) -> std::pin::Pin<Box<dyn Future<Output = String> + Send + '_>> {
        Box::pin(async move { text })
    }
    fn connect<'a>(&'a self, _: &'a str, _: &'a str) -> OutboundFuture<'a, Admitted> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn http_mcp_transport_reports_connect_timeout() {
    let server = McpServerPolicy {
        slug: Cow::Borrowed("slow-srv"),
        endpoint_url: Cow::Borrowed("https://slow.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    };
    let err = super::HttpMcpTransport::connect_with_timeout(
        &server,
        &HangingOutbound,
        std::time::Duration::from_millis(15),
    )
    .await
    .unwrap_err();
    let rendered = err.to_string();
    assert!(
        rendered.contains("timed out connecting to MCP server `slow-srv`"),
        "{rendered}"
    );
}

#[tokio::test]
async fn should_list_http_mcp_tools() {
    let script = "import json,sys\nfor r in sys.stdin:\n m=json.loads(r); k=m.get('method')\n if k=='initialize': res={'protocolVersion':m['params']['protocolVersion'],'capabilities':{'tools':{}},'serverInfo':{'name':'s','version':'1'}}\n elif k=='tools/list': res={'tools':[{'name':'ping','description':'Ping','inputSchema':{'type':'object'}}]}\n else: continue\n sys.stdout.write(json.dumps({'jsonrpc':'2.0','id':m['id'],'result':res})+'\\n'); sys.stdout.flush()\n";
    let env = Arc::new(guffbolt::tools::LocalEnv::new(std::env::temp_dir()).unwrap());
    let spawn = guffbolt::tools::env::Spawn::program("python3").args(["-u", "-c", script]);
    let server = guffbolt::tools::mcp::Server::stdio("docs", env, &spawn)
        .await
        .unwrap();
    let listed = super::HttpMcpTransport::list_tools(Arc::new(server))
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed.first().unwrap().name(), "mcp__docs__ping");
}

#[derive(Debug)]
struct CountingConnector {
    calls: Arc<std::sync::atomic::AtomicUsize>,
    delay: std::time::Duration,
    slug_calls: Arc<dashmap::DashMap<String, usize>>,
}

impl McpTransport for CountingConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        let calls = Arc::clone(&self.calls);
        let slug_calls = Arc::clone(&self.slug_calls);
        let delay = self.delay;
        let slug = server.slug.as_ref().to_owned();
        Box::pin(async move {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *slug_calls.entry(slug.clone()).or_insert(0) += 1;
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            Ok(vec![Box::new(StaticTool {
                name: format!("mcp__{slug}__ping"),
                params: json!({"type": "object"}),
                output: ToolOutput::succeeded(format!("pong:{slug}")),
            }) as Box<ContextTool<'static>>])
        })
    }
}

#[tokio::test]
async fn lazy_mcp_makes_zero_connections_until_searched_or_called() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connector = CountingConnector {
        calls: Arc::clone(&calls),
        delay: std::time::Duration::ZERO,
        slug_calls: Arc::new(dashmap::DashMap::new()),
    };
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("alpha"),
        endpoint_url: Cow::Borrowed("https://alpha.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let fixture = RunFixture::new();
    let run = fixture
        .run()
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(built.connected_mcp_tools().is_empty());

    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-search".to_owned(),
    };
    let out = built
        .tool(TOOL_SEARCH)
        .unwrap()
        .call(
            &json!({"query": "alpha ping"}),
            ToolContext {
                agent: None,
                run: &run,
                call_ref: &call_ref,
            },
        )
        .await;
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(out.text.contains("mcp__alpha__ping"));
}

#[tokio::test]
async fn direct_mcp_tool_call_connects_only_target_server() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let slug_calls = Arc::new(dashmap::DashMap::new());
    let connector = CountingConnector {
        calls: Arc::clone(&calls),
        delay: std::time::Duration::ZERO,
        slug_calls: Arc::clone(&slug_calls),
    };
    let servers = [
        McpServerPolicy {
            slug: Cow::Borrowed("alpha"),
            endpoint_url: Cow::Borrowed("https://alpha.example/mcp"),
            auth_kind: Cow::Borrowed("none"),
            secret_name: None,
            auth_header: None,
        },
        McpServerPolicy {
            slug: Cow::Borrowed("beta"),
            endpoint_url: Cow::Borrowed("https://beta.example/mcp"),
            auth_kind: Cow::Borrowed("none"),
            secret_name: None,
            auth_header: None,
        },
    ];
    let fixture = RunFixture::new();
    let run = fixture
        .run()
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector);
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    let lazy = built.lazy_mcp().unwrap();
    let tool = lazy
        .ensure_server_for_tool("mcp__alpha__ping")
        .await
        .unwrap();
    assert_eq!(tool.name(), "mcp__alpha__ping");
    assert_eq!(slug_calls.get("alpha").map(|v| *v), Some(1));
    assert_eq!(slug_calls.get("beta").map(|v| *v), None);
}

#[tokio::test]
async fn shared_cache_coalesces_concurrent_connects_and_isolates_workspaces() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connector = CountingConnector {
        calls: Arc::clone(&calls),
        delay: std::time::Duration::from_millis(25),
        slug_calls: Arc::new(dashmap::DashMap::new()),
    };
    let cache = super::McpDiscoveryCache::new();
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("shared"),
        endpoint_url: Cow::Borrowed("https://shared.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let fixture = RunFixture::new();
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);

    let runs: Vec<_> = (0..8)
        .map(|_| {
            fixture
                .run()
                .with_workspace_id("ws-a")
                .with_mcp_servers(&servers)
                .with_mcp_transport(&connector)
                .with_mcp_cache(cache.clone())
        })
        .collect();
    let backends: Vec<_> = runs
        .iter()
        .map(|run| Backends::new(run, &slot, None))
        .collect();
    let mut built = Vec::new();
    for backend in &backends {
        built.push(backend.tools_with_mcp(&[TOOL_SEARCH]).unwrap());
    }
    futures_util::future::join_all(built.iter().map(async |tools| {
        tools.ensure_mcp_connected().await;
        assert_eq!(tools.connected_mcp_tools().len(), 1);
    }))
    .await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "concurrent runs for the same workspace server must coalesce into one connect"
    );

    let ws_b_run = fixture
        .run()
        .with_workspace_id("ws-b")
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector)
        .with_mcp_cache(cache);
    let ws_b_backends = Backends::new(&ws_b_run, &slot, None);
    let ws_b_built = ws_b_backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    ws_b_built.ensure_mcp_connected().await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "different workspaces must never share cached MCP discovery entries"
    );
}

#[derive(Debug)]
struct Status429Connector {
    status_url: String,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl McpTransport for Status429Connector {
    fn connect<'a>(
        &'a self,
        _server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        let url = self.status_url.clone();
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            #[expect(
                clippy::disallowed_methods,
                reason = "loopback test fixture producing a real reqwest HTTP 429 status error"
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

#[tokio::test]
async fn http_429_triggers_per_server_cooldown_skipping_subsequent_connects() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0_u8; 512];
            drop(stream.read(&mut buf).await);
            let resp = b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n";
            drop(stream.write_all(resp).await);
        }
    });

    let capture = af_core::test_util::trace::Capture::install();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connector = Status429Connector {
        status_url: format!("http://{addr}/mcp"),
        calls: Arc::clone(&calls),
    };
    let cache = super::McpDiscoveryCache::with_settings(
        std::time::Duration::from_secs(300),
        16,
        std::time::Duration::from_secs(30),
        std::time::Duration::from_secs(300),
    );
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("sentry-rl"),
        endpoint_url: Cow::Borrowed("https://sentry.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let fixture = RunFixture::new();
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);

    let first_run = fixture
        .run()
        .with_workspace_id("ws-rl")
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector)
        .with_mcp_cache(cache.clone());
    Backends::new(&first_run, &slot, None)
        .tools_with_mcp(&[TOOL_SEARCH])
        .unwrap()
        .ensure_mcp_connected()
        .await;
    server.await.unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let second_run = fixture
        .run()
        .with_workspace_id("ws-rl")
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector)
        .with_mcp_cache(cache);
    Backends::new(&second_run, &slot, None)
        .tools_with_mcp(&[TOOL_SEARCH])
        .unwrap()
        .ensure_mcp_connected()
        .await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "second attempt during 429 cooldown must not contact upstream"
    );

    let events = capture.events();
    assert!(
        events.iter().any(|ev| {
            ev.field("event") == Some("mcp_server_connect_skipped_cooldown")
                && ev.field("slug") == Some("sentry-rl")
        }),
        "expected mcp_server_connect_skipped_cooldown event in {events:?}"
    );
}

#[test]
fn mcp_tool_slug_requires_non_empty_slug_and_tool() {
    assert_eq!(super::mcp_tool_slug("mcp__acme__ping"), Some("acme"));
    assert!(super::is_mcp_tool_name("mcp__acme__ping"));
    assert_eq!(super::mcp_tool_slug("mcp__acme__"), None);
    assert_eq!(super::mcp_tool_slug("mcp____ping"), None);
    assert_eq!(super::mcp_tool_slug("plain_tool"), None);
}

#[tokio::test]
async fn empty_workspace_id_bypasses_shared_mcp_cache() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connector = CountingConnector {
        calls: Arc::clone(&calls),
        delay: std::time::Duration::ZERO,
        slug_calls: Arc::new(dashmap::DashMap::new()),
    };
    let cache = super::McpDiscoveryCache::new();
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("no-ws"),
        endpoint_url: Cow::Borrowed("https://nows.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let fixture = RunFixture::new();
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    for _ in 0..2 {
        let run = fixture
            .run()
            .with_mcp_servers(&servers)
            .with_mcp_transport(&connector)
            .with_mcp_cache(cache.clone());
        Backends::new(&run, &slot, None)
            .tools_with_mcp(&[TOOL_SEARCH])
            .unwrap()
            .ensure_mcp_connected()
            .await;
    }
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "empty workspace_id must never hit the shared cache"
    );
}

#[tokio::test]
async fn cache_path_fails_closed_when_egress_refuses_host() {
    let capture = af_core::test_util::trace::Capture::install();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connector = CountingConnector {
        calls: Arc::clone(&calls),
        delay: std::time::Duration::ZERO,
        slug_calls: Arc::new(dashmap::DashMap::new()),
    };
    let cache = super::McpDiscoveryCache::new();
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("blocked"),
        endpoint_url: Cow::Borrowed("https://blocked.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let mut fixture = RunFixture::new();
    fixture.policy.network_policy.http_egress = af_wire::policy::HttpEgress::Restricted;
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let run = fixture
        .run()
        .with_workspace_id("ws-denied")
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector)
        .with_mcp_cache(cache);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    built.ensure_mcp_connected().await;
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(built.connected_mcp_tools().is_empty());
    let events = capture.events();
    assert!(
        events.iter().any(|ev| {
            ev.field("event") == Some("mcp_server_connect_failed")
                && ev.field("slug") == Some("blocked")
                && ev.field("error_class") == Some("egress_refused")
        }),
        "expected egress_refused connect failure in {events:?}"
    );
}

#[tokio::test]
async fn secret_rotation_busts_cached_mcp_discovery_entry() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connector = CountingConnector {
        calls: Arc::clone(&calls),
        delay: std::time::Duration::ZERO,
        slug_calls: Arc::new(dashmap::DashMap::new()),
    };
    let cache = super::McpDiscoveryCache::new();
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("grafana"),
        endpoint_url: Cow::Borrowed("https://demo-grafana.internal/mcp"),
        auth_kind: Cow::Borrowed("bearer_secret"),
        secret_name: Some(Cow::Borrowed("grafana")),
        auth_header: None,
    }];
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let fixture_a = RunFixture::new();
    let run_a = fixture_a
        .run()
        .with_workspace_id("ws-rot")
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector)
        .with_mcp_cache(cache.clone());
    Backends::new(&run_a, &slot, None)
        .tools_with_mcp(&[TOOL_SEARCH])
        .unwrap()
        .ensure_mcp_connected()
        .await;
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let mut fixture_b = RunFixture::new();
    if let Some(Value::Object(map)) = fixture_b.policy.secrets_map.as_mut() {
        map.insert(
            "grafana".to_owned(),
            json!({ "token": "rotated-token-value", "host": "demo-grafana.internal" }),
        );
    }
    let run_b = fixture_b
        .run()
        .with_workspace_id("ws-rot")
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector)
        .with_mcp_cache(cache);
    Backends::new(&run_b, &slot, None)
        .tools_with_mcp(&[TOOL_SEARCH])
        .unwrap()
        .ensure_mcp_connected()
        .await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "rotated secret must change the cache key fingerprint and reconnect"
    );
}

#[derive(Debug)]
struct Flaky529Connector {
    status_url: String,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    fail_until: usize,
    delay: std::time::Duration,
}

impl McpTransport for Flaky529Connector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        let url = self.status_url.clone();
        let calls = Arc::clone(&self.calls);
        let fail_until = self.fail_until;
        let delay = self.delay;
        let slug = server.slug.as_ref().to_owned();
        Box::pin(async move {
            let attempt = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if attempt <= fail_until {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "loopback test fixture producing a real reqwest HTTP 529 status error"
                )]
                let err = reqwest::Client::new()
                    .get(url)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap_err();
                return Err(crate::error::Error::from(
                    guffbolt::tools::mcp::McpError::from(err),
                ));
            }
            Ok(vec![Box::new(StaticTool {
                name: format!("mcp__{slug}__ping"),
                params: json!({"type": "object"}),
                output: ToolOutput::succeeded("recovered"),
            }) as Box<ContextTool<'static>>])
        })
    }
}

#[tokio::test]
async fn coalesced_529_records_single_failure_and_recovers_after_cooldown_in_same_run() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0_u8; 512];
            drop(stream.read(&mut buf).await);
            let resp = b"HTTP/1.1 529 Overloaded\r\nContent-Length: 0\r\n\r\n";
            drop(stream.write_all(resp).await);
        }
    });

    let capture = af_core::test_util::trace::Capture::install();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connector = Flaky529Connector {
        status_url: format!("http://{addr}/mcp"),
        calls: Arc::clone(&calls),
        fail_until: 1,
        delay: std::time::Duration::from_millis(25),
    };
    let cache = super::McpDiscoveryCache::with_settings(
        std::time::Duration::from_secs(300),
        16,
        std::time::Duration::from_millis(60),
        std::time::Duration::from_secs(5),
    );
    let servers = [McpServerPolicy {
        slug: Cow::Borrowed("flaky-529"),
        endpoint_url: Cow::Borrowed("https://flaky.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    let fixture = RunFixture::new();
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);
    let runs: Vec<_> = (0..4)
        .map(|_| {
            fixture
                .run()
                .with_workspace_id("ws-529")
                .with_mcp_servers(&servers)
                .with_mcp_transport(&connector)
                .with_mcp_cache(cache.clone())
        })
        .collect();
    let backends: Vec<_> = runs
        .iter()
        .map(|run| Backends::new(run, &slot, None))
        .collect();
    let mut built = Vec::new();
    for backend in &backends {
        built.push(backend.tools_with_mcp(&[TOOL_SEARCH]).unwrap());
    }
    futures_util::future::join_all(
        built
            .iter()
            .map(super::super::RunTools::ensure_mcp_connected),
    )
    .await;
    server.await.unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let failed_events = capture
        .events()
        .into_iter()
        .filter(|ev| {
            ev.field("event") == Some("mcp_server_connect_failed")
                && ev.field("slug") == Some("flaky-529")
        })
        .count();
    assert_eq!(
        failed_events, 1,
        "coalesced 529 waiters must emit only one failure warning and streak increment"
    );

    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    built.first().unwrap().ensure_mcp_connected().await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "same run must retry after cooldown expires because get_or_try_init does not cache failures"
    );
    assert_eq!(built.first().unwrap().connected_mcp_tools().len(), 1);
}

#[tokio::test]
async fn rate_limit_streak_doubles_stays_capped_past_max_expiry_and_resets_on_success() {
    let cache = super::McpDiscoveryCache::with_settings(
        std::time::Duration::from_secs(300),
        16,
        std::time::Duration::from_millis(20),
        std::time::Duration::from_millis(50),
    );
    let server = McpServerPolicy {
        slug: Cow::Borrowed("cap-srv"),
        endpoint_url: Cow::Borrowed("https://cap.example/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    };
    let key = super::McpCacheKey::of("ws-cap", &server, "digest".to_owned());
    let now = std::time::Instant::now();
    // 20ms -> 40ms -> 50ms (cap)
    assert_eq!(
        cache.record_rate_limit(key.clone(), now).await,
        std::time::Duration::from_millis(20)
    );
    assert_eq!(
        cache.record_rate_limit(key.clone(), now).await,
        std::time::Duration::from_millis(40)
    );
    assert_eq!(
        cache.record_rate_limit(key.clone(), now).await,
        std::time::Duration::from_millis(50)
    );
    // Even after max_cooldown (50ms) elapses, streak survives (TTL = 2 * max_cooldown = 100ms).
    tokio::time::sleep(std::time::Duration::from_millis(65)).await;
    assert_eq!(
        cache
            .record_rate_limit(key.clone(), std::time::Instant::now())
            .await,
        std::time::Duration::from_millis(50),
        "repeated failure immediately after max_cooldown expires must remain capped"
    );
    // Clearing on a successful connect resets back to base_cooldown.
    cache.clear_cooldown(&key).await;
    assert_eq!(
        cache
            .record_rate_limit(key, std::time::Instant::now())
            .await,
        std::time::Duration::from_millis(20)
    );
}

#[derive(Debug)]
struct PartialFailConnector;

impl McpTransport for PartialFailConnector {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        _outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        let slug = server.slug.as_ref().to_owned();
        Box::pin(async move {
            if slug == "fail-srv" {
                return Err(crate::error::mcp_connect_timeout(
                    &slug,
                    std::time::Duration::from_secs(1),
                ));
            }
            Ok(vec![Box::new(StaticTool {
                name: format!("mcp__{slug}__ping"),
                params: json!({"type": "object"}),
                output: ToolOutput::succeeded("ok"),
            }) as Box<ContextTool<'static>>])
        })
    }
}

#[tokio::test]
async fn lazy_mcp_debug_default_empty_search_and_partial_failure_paths() {
    let cache = super::McpDiscoveryCache::default();
    assert!(format!("{cache:?}").contains("McpDiscoveryCache"));

    let fixture = RunFixture::new();
    let slot = AgentSlot::unavailable(Unavailable::NoSandbox);

    // No MCP servers configured: ensure_mcp_connected is a no-op.
    let plain_run = fixture.run();
    let plain_backends = Backends::new(&plain_run, &slot, None);
    let plain_built = plain_backends.tools_with_mcp::<&str>(&[]).unwrap();
    plain_built.ensure_mcp_connected().await;
    assert!(plain_built.lazy_mcp().is_none());

    let servers = [
        McpServerPolicy {
            slug: Cow::Borrowed("ok-srv"),
            endpoint_url: Cow::Borrowed("https://ok.example/mcp"),
            auth_kind: Cow::Borrowed("none"),
            secret_name: None,
            auth_header: None,
        },
        McpServerPolicy {
            slug: Cow::Borrowed("fail-srv"),
            endpoint_url: Cow::Borrowed("https://fail.example/mcp"),
            auth_kind: Cow::Borrowed("none"),
            secret_name: None,
            auth_header: None,
        },
    ];
    let connector = PartialFailConnector;
    let run = fixture
        .run()
        .with_mcp_servers(&servers)
        .with_mcp_transport(&connector);
    let backends = Backends::new(&run, &slot, None);
    let built = backends.tools_with_mcp(&[TOOL_SEARCH]).unwrap();
    let lazy = built.lazy_mcp().unwrap();
    let debug = format!("{lazy:?}");
    assert!(debug.contains("LazyMcp") && debug.contains("LazyServer"));

    assert!(
        lazy.ensure_server_for_tool("mcp__fail-srv__ping")
            .await
            .is_none()
    );

    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-miss".to_owned(),
    };
    let miss = built
        .tool(TOOL_SEARCH)
        .unwrap()
        .call(
            &json!({"query": "zzznomatch"}),
            ToolContext {
                agent: None,
                run: &run,
                call_ref: &call_ref,
            },
        )
        .await;
    assert!(miss.text.contains("no deferred tool matches zzznomatch"));

    let found = lazy.search("ok-srv", 8).await;
    assert_eq!(found.len(), 1);
    let specs = lazy.loaded_specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs.first().map(|s| s.name), Some("mcp__ok-srv__ping"));
}
