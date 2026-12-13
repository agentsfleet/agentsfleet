//! Live Postgres proof that `McpServers::probe_record` emits
//! `agentsfleet.mcp.probe_ms` on both successful and failed probes.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet preconditions"
)]

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_observability::metrics::declared::mcp as declared_mcp;
use af_observability::metrics::label::mcp::McpOutcome;
use af_observability::semconv;
use af_observability::test_util::Capture;
use afd_connector::mcp::probe::test_probe_failed;
use afd_connector::mcp::{
    AuthKind, McpEndpointUrl, McpProbe, McpServers, McpSlug, NewMcpServer, ProbeTarget, ProbedTool,
};
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::Vault;
use jiff::Timestamp;

const FIXTURE_KEK_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const NOW: Timestamp = Timestamp::constant(1_765_000_000, 0);

#[derive(Debug, Default)]
struct ToggleProbe {
    fail: AtomicBool,
}

impl McpProbe for ToggleProbe {
    fn probe<'a>(
        &'a self,
        _target: &'a ProbeTarget<'a>,
    ) -> Pin<Box<dyn Future<Output = afd_connector::Result<Vec<ProbedTool>>> + Send + 'a>> {
        Box::pin(async move {
            if self.fail.load(Ordering::SeqCst) {
                return Err(test_probe_failed("simulated probe failure"));
            }
            Ok(vec![ProbedTool {
                name: "ping".to_owned(),
                description: "Ping".to_owned(),
            }])
        })
    }
}

async fn setup_servers(probe: Arc<ToggleProbe>) -> (afd_db::Db, Uuid7, McpServers) {
    let database = TestDatabase::shared().open(DbRole::Api, &[]).await;
    let (tenant, workspace) = (mint_id(), mint_id());
    let mut conn = database.acquire().await.expect("pooled conn");
    TenantSeed::new(&tenant)
        .name("mcp metrics")
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    let vault = Vault::new(
        database.clone(),
        Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("kek")),
        Entropy::new(),
    );
    let servers = McpServers::with_probe(database.clone(), vault, Entropy::new(), probe);
    (database, workspace, servers)
}

#[tokio::test]
async fn integration_mcp_probe_emits_latency_histogram() {
    let capture = Capture::install();
    let probe = Arc::new(ToggleProbe::default());
    let (database, workspace, servers) = setup_servers(Arc::clone(&probe)).await;
    let created = servers
        .create(
            &workspace,
            NewMcpServer {
                slug: McpSlug::parse("probe-metrics").expect("slug"),
                display_name: "Probe Metrics".to_owned(),
                endpoint_url: McpEndpointUrl::parse("https://mcp.example.com/rpc").expect("url"),
                auth_kind: AuthKind::None,
                secret_name: None,
                auth_header: None,
                enabled: true,
            },
            NOW,
        )
        .await
        .expect("create server");

    let ok_labels = [(semconv::LABEL_OUTCOME, McpOutcome::Ok.as_str())];
    let fail_labels = [(semconv::LABEL_OUTCOME, McpOutcome::Failed.as_str())];
    let ok_before = capture.histogram_count(declared_mcp::MCP_PROBE_MS.wire_name(), &ok_labels);
    let fail_before = capture.histogram_count(declared_mcp::MCP_PROBE_MS.wire_name(), &fail_labels);

    servers.probe_record(&created, NOW).await.expect("ok probe");
    let updated = servers.get(&workspace, &created.id).await.expect("reload");
    probe.fail.store(true, Ordering::SeqCst);
    let failed_err = servers
        .probe_record(&updated, NOW)
        .await
        .expect_err("failed probe");
    assert_eq!(failed_err.code(), af_core::error_code::MCP_PROBE_FAILED);

    assert_eq!(
        capture.histogram_count(declared_mcp::MCP_PROBE_MS.wire_name(), &ok_labels),
        ok_before + 1
    );
    assert_eq!(
        capture.histogram_count(declared_mcp::MCP_PROBE_MS.wire_name(), &fail_labels),
        fail_before + 1
    );
    servers
        .delete(&workspace, &created.id)
        .await
        .expect("cleanup server");
    drop(database);
}
