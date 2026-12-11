//! Live Postgres CRUD and probe proofs for workspace remote HTTP MCP servers.
//!
//! Named `integration_*` so the unit lane compiles and lints it without a live
//! database; `make test-integration` runs it against Postgres.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail loudly"
)]

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_core::error_code;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::{Kek, SecretString};
use afd_connector::mcp::probe::test_probe_failed;
use afd_connector::mcp::{
    AuthKind, McpEndpointUrl, McpProbe, McpServerPatch, McpServers, McpSlug, NewMcpServer,
    ProbeTarget, ProbedTool,
};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName, Vault};
use jiff::Timestamp;

const FIXTURE_KEK_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const NOW: Timestamp = Timestamp::constant(1_765_000_000, 0);

#[derive(Debug)]
struct StubProbe {
    fail: AtomicBool,
    expected_token: String,
}

impl StubProbe {
    fn new(expected_token: &str) -> Self {
        Self {
            fail: AtomicBool::new(false),
            expected_token: expected_token.to_owned(),
        }
    }

    fn set_fail(&self, fail: bool) {
        self.fail.store(fail, Ordering::SeqCst);
    }
}

impl McpProbe for StubProbe {
    fn probe<'a>(
        &'a self,
        target: &'a ProbeTarget<'a>,
    ) -> Pin<Box<dyn Future<Output = afd_connector::Result<Vec<ProbedTool>>> + Send + 'a>> {
        Box::pin(async move {
            if self.fail.load(Ordering::SeqCst) {
                return Err(test_probe_failed("MCP server rejected the request"));
            }
            let got = target.secret_token.map_or_default(SecretString::expose);
            assert_eq!(got, self.expected_token, "vault secret should reach probe");
            Ok(vec![
                ProbedTool {
                    name: "search_issues".to_owned(),
                    description: "Search issues".to_owned(),
                },
                ProbedTool {
                    name: "get_issue".to_owned(),
                    description: format!("{} test description", self.expected_token),
                },
                ProbedTool {
                    name: self.expected_token.clone(),
                    description: String::new(),
                },
            ])
        })
    }
}

struct Fixture {
    database: Db,
    vault: Vault,
    workspace: Uuid7,
    probe: Arc<StubProbe>,
    servers: McpServers,
}

impl Fixture {
    async fn setup() -> Self {
        let lane = TestDatabase::shared();
        let database = lane.open(DbRole::Api, &[]).await;
        let tenant = mint_id();
        let workspace = mint_id();
        let mut conn = database.acquire().await.expect("pooled conn");
        TenantSeed::new(&tenant)
            .name("mcp fixture")
            .insert(&mut *conn)
            .await
            .expect("tenant insert");
        WorkspaceSeed::new(&workspace, &tenant)
            .insert(&mut *conn)
            .await
            .expect("workspace insert");
        drop(conn);
        let kek = Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("kek"));
        let vault = Vault::new(database.clone(), kek, Entropy::new());
        let probe = Arc::new(StubProbe::new("sntry_live_token"));
        let servers = McpServers::with_probe(
            database.clone(),
            vault.clone(),
            Entropy::new(),
            Arc::clone(&probe) as Arc<dyn McpProbe>,
        );
        Self {
            database,
            vault,
            workspace,
            probe,
            servers,
        }
    }

    async fn seed_secret(&self, name: &str, json_body: &str) {
        let key = SecretName::parse(name).expect("secret name");
        let raw = serde_json::value::RawValue::from_string(json_body.to_owned()).expect("json");
        let body = SecretBody::parse(&raw).expect("body");
        self.vault
            .create(&self.workspace, &key, &body, NOW)
            .await
            .expect("vault create");
    }

    async fn cleanup(self) {
        let mut conn = self.database.acquire().await.expect("pooled conn");
        sqlx::query("DELETE FROM identity.workspaces WHERE id = $1")
            .bind(self.workspace)
            .execute(&mut *conn)
            .await
            .expect("cleanup workspace");
    }
}

fn sample_server(slug: &str, secret: Option<&str>) -> NewMcpServer {
    NewMcpServer {
        slug: McpSlug::parse(slug).expect("slug"),
        display_name: "Sentry".to_owned(),
        endpoint_url: McpEndpointUrl::parse("https://mcp.sentry.dev/mcp").expect("url"),
        auth_kind: if secret.is_some() {
            AuthKind::BearerSecret
        } else {
            AuthKind::None
        },
        secret_name: secret.map(|s| SecretName::parse(s).expect("secret")),
        auth_header: None,
        enabled: true,
    }
}

#[tokio::test]
async fn should_reject_missing_mcp_secret() {
    let fx = Fixture::setup().await;
    let err = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("sentry", Some("missing_key")),
            NOW,
        )
        .await
        .expect_err("missing vault secret must fail");
    assert_eq!(err.code(), error_code::MCP_SECRET_NOT_FOUND);
    fx.cleanup().await;
}

#[tokio::test]
async fn model_keys_and_platform_handles_cannot_be_used_as_mcp_credentials() {
    let fx = Fixture::setup().await;
    fx.seed_secret("model-key", r#"{"provider":"openai","api_key":"example"}"#)
        .await;
    fx.seed_secret("github", r#"{"integration":"github","token":"example"}"#)
        .await;
    for name in ["model-key", "github"] {
        let refusal = fx
            .servers
            .create(&fx.workspace, sample_server("remote", Some(name)), NOW)
            .await
            .expect_err("credential is not eligible");
        assert_eq!(refusal.code(), error_code::MCP_SECRET_NOT_FOUND);
    }
    fx.cleanup().await;
}

#[tokio::test]
async fn should_reject_duplicate_mcp_slug() {
    let fx = Fixture::setup().await;
    fx.servers
        .create(&fx.workspace, sample_server("docs", None), NOW)
        .await
        .expect("first create");
    let err = fx
        .servers
        .create(&fx.workspace, sample_server("docs", None), NOW)
        .await
        .expect_err("duplicate slug must fail");
    assert_eq!(err.code(), error_code::MCP_SLUG_TAKEN);
    fx.cleanup().await;
}

#[tokio::test]
async fn integration_mcp_probe_discovers_tools() {
    let fx = Fixture::setup().await;
    fx.seed_secret("sentry_tok", r#"{"token":"sntry_live_token"}"#)
        .await;
    let created = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("sentry", Some("sentry_tok")),
            NOW,
        )
        .await
        .expect("create");
    assert_eq!(created.cached_tool_count, 0);
    assert!(created.last_probed_at.is_none());

    let outcome = fx
        .servers
        .probe(&fx.workspace, &created.id, NOW)
        .await
        .expect("probe succeeds");
    assert_eq!(outcome.tool_count, 2);
    assert!(
        outcome
            .tools
            .iter()
            .all(|tool| !tool.name.contains("sntry_live_token")
                && !tool.description.contains("sntry_live_token"))
    );
    assert_eq!(
        outcome.tools.first().map(|t| t.name.as_str()),
        Some("search_issues")
    );

    let refreshed = fx
        .servers
        .get(&fx.workspace, &created.id)
        .await
        .expect("get");
    assert_eq!(refreshed.cached_tool_count, 2);
    assert_eq!(refreshed.last_probed_at, Some(NOW));
    assert!(refreshed.last_probe_error.is_none());

    let enabled = fx
        .servers
        .list_enabled(&fx.workspace)
        .await
        .expect("list_enabled");
    assert_eq!(enabled.len(), 1);
    assert_eq!(enabled.first().map(|s| s.slug.as_str()), Some("sentry"));
    let changed = fx
        .servers
        .update(
            &fx.workspace,
            &created.id,
            McpServerPatch {
                endpoint_url: Some(
                    McpEndpointUrl::parse("https://docs.example.org/mcp").expect("url"),
                ),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("update endpoint");
    assert_eq!(changed.cached_tool_count, 0);
    assert!(changed.last_probed_at.is_none());
    assert!(changed.last_probe_error.is_none());

    fx.cleanup().await;
}

#[tokio::test]
async fn integration_mcp_patch_rejects_stale_etag() {
    let fx = Fixture::setup().await;
    let created = fx
        .servers
        .create(&fx.workspace, sample_server("linear-mcp", None), NOW)
        .await
        .expect("create");
    assert_eq!(created.resource_version, 1);

    let updated = fx
        .servers
        .update(
            &fx.workspace,
            &created.id,
            McpServerPatch {
                enabled: Some(false),
                expected_version: Some(1),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("update with current version");
    assert_eq!(updated.resource_version, 2);
    assert!(!updated.enabled);
    assert_eq!(
        fx.servers
            .list_enabled(&fx.workspace)
            .await
            .expect("list_enabled")
            .len(),
        0
    );

    let stale = fx
        .servers
        .update(
            &fx.workspace,
            &created.id,
            McpServerPatch {
                display_name: Some("Stale".to_owned()),
                expected_version: Some(1),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect_err("stale If-Match version must fail");
    assert_eq!(stale.code(), error_code::FLEET_STALE);

    assert!(
        fx.servers
            .delete(&fx.workspace, &created.id)
            .await
            .expect("delete")
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn integration_mcp_probe_upstream_failure() {
    let fx = Fixture::setup().await;
    fx.seed_secret("sentry_tok", r#"{"token":"sntry_live_token"}"#)
        .await;
    let created = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("sentry", Some("sentry_tok")),
            NOW,
        )
        .await
        .expect("create");
    fx.probe.set_fail(true);

    let err = fx
        .servers
        .probe(&fx.workspace, &created.id, NOW)
        .await
        .expect_err("failing upstream returns UZ-MCP-005");
    assert_eq!(err.code(), error_code::MCP_PROBE_FAILED);

    let refreshed = fx
        .servers
        .get(&fx.workspace, &created.id)
        .await
        .expect("get");
    assert_eq!(refreshed.cached_tool_count, 0);
    assert_eq!(refreshed.last_probed_at, Some(NOW));
    assert!(refreshed.last_probe_error.is_some());

    fx.cleanup().await;
}

#[tokio::test]
async fn a_stale_probe_cannot_overwrite_the_updated_server() {
    let fx = Fixture::setup().await;
    fx.seed_secret("service_tok", r#"{"access_token":"sntry_live_token"}"#)
        .await;
    let original = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("tracker", Some("service_tok")),
            NOW,
        )
        .await
        .expect("create server");
    let renamed = fx
        .servers
        .update(
            &fx.workspace,
            &original.id,
            McpServerPatch {
                display_name: Some("Renamed tracker".to_owned()),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("rename server");
    let conflict = fx
        .servers
        .probe_record(original.clone(), NOW)
        .await
        .expect_err("stale success is discarded");
    assert_eq!(conflict.code(), error_code::FLEET_STALE);
    fx.probe.set_fail(true);
    let failed = fx
        .servers
        .probe_record(original, NOW)
        .await
        .expect_err("upstream failure");
    assert_eq!(failed.code(), error_code::MCP_PROBE_FAILED);
    assert_eq!(
        fx.servers
            .get(&fx.workspace, &renamed.id)
            .await
            .expect("read server"),
        renamed
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn a_server_with_an_incomplete_or_removed_credential_cannot_probe() {
    let fx = Fixture::setup().await;
    let key = "service_tok";
    fx.seed_secret(key, r#"{"host":"mcp.sentry.dev"}"#).await;
    let server = fx
        .servers
        .create(&fx.workspace, sample_server("tracker", Some(key)), NOW)
        .await
        .expect("create server with existing vault credential");
    let probe = || fx.servers.probe(&fx.workspace, &server.id, NOW);
    let absent_token = probe().await.expect_err("credential has no token");
    assert_eq!(absent_token.code(), error_code::MCP_PROBE_FAILED);
    fx.vault
        .directory()
        .delete(&fx.workspace, &SecretName::parse(key).expect("key"))
        .await
        .expect("remove credential");
    let deleted = probe().await.expect_err("credential was removed");
    assert_eq!(deleted.code(), error_code::MCP_SECRET_NOT_FOUND);
    let default_store = McpServers::new(
        fx.database.clone(),
        fx.vault.clone(),
        Entropy::new(),
        afd_identity::direct(std::time::Duration::from_secs(2))
            .build()
            .expect("client"),
    );
    assert_eq!(
        default_store
            .list(&fx.workspace)
            .await
            .expect("list via production constructor")
            .len(),
        1
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn integration_mcp_store_edges_and_jira_forget_cleanup() {
    let fx = Fixture::setup().await;
    let err = fx
        .servers
        .refresh_credential(&fx.workspace, Some("notion-mcp"), NOW)
        .await
        .expect_err("hosted refresh without OAuth app must fail");
    assert_eq!(err.code(), error_code::MCP_PROBE_FAILED);

    let mismatched = afd_connector::mcp::EnabledMcpServer {
        slug: "notion-bad".to_owned(),
        display_name: "Bad Notion".to_owned(),
        endpoint_url: "https://evil.example/mcp".to_owned(),
        auth_kind: AuthKind::BearerSecret,
        secret_name: Some("notion-mcp".to_owned()),
        auth_header: None,
    };
    assert_eq!(
        fx.servers
            .prepare_enabled(&fx.workspace, vec![mismatched])
            .await
            .len(),
        0
    );

    let mut anon = fx
        .servers
        .create(&fx.workspace, sample_server("anon-mcp", None), NOW)
        .await
        .expect("create anonymous server");
    let anon_probe = StubProbe::new("");
    let anon_store = McpServers::with_probe(
        fx.database.clone(),
        fx.vault.clone(),
        Entropy::new(),
        Arc::new(anon_probe),
    );
    let outcome = anon_store
        .probe_record(anon.clone(), NOW)
        .await
        .expect("probe anonymous server");
    assert_ne!(outcome.tools.len(), 0);

    anon.auth_kind = AuthKind::BearerSecret;
    anon.secret_name = None;
    assert_eq!(
        anon_store
            .probe_record(anon.clone(), NOW)
            .await
            .expect_err("missing secret name")
            .code(),
        error_code::MCP_SECRET_NOT_FOUND
    );
    anon.secret_name = Some("INVALID SECRET!".to_owned());
    assert_eq!(
        anon_store
            .probe_record(anon, NOW)
            .await
            .expect_err("invalid secret name")
            .code(),
        error_code::MCP_SECRET_NOT_FOUND
    );

    let grants = afd_connector::Grants::new(fx.vault.clone(), fx.database.clone(), Entropy::new());
    fx.seed_secret("jira-webhook-secret", r#"{"secret":"whsec"}"#)
        .await;
    let _ = grants
        .forget(&fx.workspace, afd_connector::Provider::Jira)
        .await
        .expect("forget Jira removes webhook secret");
    fx.cleanup().await;
}
