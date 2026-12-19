//! Shared Postgres fixture and stub probe for workspace MCP server tests.
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::{Kek, SecretString};
use afd_connector::mcp::probe::test_probe_failed;
use afd_connector::mcp::{
    AuthKind, McpEndpointUrl, McpProbe, McpServers, McpSlug, NewMcpServer, ProbeTarget, ProbedTool,
};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use jiff::Timestamp;

const FIXTURE_KEK_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
pub(crate) const NOW: Timestamp = Timestamp::constant(1_765_000_000, 0);

#[derive(Debug)]
pub(crate) struct StubProbe {
    fail: AtomicBool,
    expected_token: String,
}

impl StubProbe {
    pub(crate) fn new(expected_token: &str) -> Self {
        Self {
            fail: AtomicBool::new(false),
            expected_token: expected_token.to_owned(),
        }
    }

    pub(crate) fn set_fail(&self, fail: bool) {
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

pub(crate) struct Fixture {
    pub(crate) database: Db,
    pub(crate) vault: Vault,
    pub(crate) workspace: Uuid7,
    pub(crate) probe: Arc<StubProbe>,
    pub(crate) servers: McpServers,
}

impl Fixture {
    pub(crate) async fn setup() -> Self {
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

    pub(crate) async fn seed_secret(&self, name: &str, kind: Kind, json_body: &str) {
        let key = SecretName::parse(name).expect("secret name");
        let raw = serde_json::value::RawValue::from_string(json_body.to_owned()).expect("json");
        let body = SecretBody::parse(&raw, kind).expect("body");
        self.vault
            .create(&self.workspace, &key, &body, NOW)
            .await
            .expect("vault create");
    }

    pub(crate) async fn cleanup(self) {
        let mut conn = self.database.acquire().await.expect("pooled conn");
        sqlx::query("DELETE FROM identity.workspaces WHERE id = $1")
            .bind(self.workspace)
            .execute(&mut *conn)
            .await
            .expect("cleanup workspace");
    }
}

pub(crate) fn sample_server(slug: &str, secret: Option<&str>) -> NewMcpServer {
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
