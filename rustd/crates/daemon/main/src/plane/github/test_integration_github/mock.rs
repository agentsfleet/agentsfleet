//! Loopback mock GitHub HTTP server and live-Postgres tenant fixture.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_app::{Apps, Exchange, Grant, Grants, Install, InstallClaim, PlatformApp, Provider};
use afd_credential::credential::{Ask, Broker, Exchanger, Minted, NEVER_EXPIRES, Outcome};
use afd_credential::secrets::app::{AppCredential, Registry};
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TenantSeed, TestDatabase, mint_id};
use afd_vault::{Kind, SecretBody, Vault};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use super::super::LiveGithubDirectory;

#[derive(Debug)]
struct ScriptedExchanger(Arc<RwLock<Outcome>>);

impl Exchanger for ScriptedExchanger {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn AppCredential,
        _ask: Ask<'a>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        Box::pin(async { self.0.read().await.clone() })
    }
}

#[derive(Debug, Default)]
pub(super) struct MockGithub {
    pub(super) repo_calls: AtomicUsize,
    pub(super) branch_calls: AtomicUsize,
    pub(super) repo_status: RwLock<StatusCode>,
    pub(super) rate_limit_header: RwLock<bool>,
    pub(super) repo_error_body: RwLock<String>,
    pub(super) branch_status: RwLock<StatusCode>,
    pub(super) repo_pages: RwLock<BTreeMap<usize, serde_json::Value>>,
    pub(super) branch_pages: RwLock<BTreeMap<(String, usize), serde_json::Value>>,
    pub(super) raw_repo_body: RwLock<Option<String>>,
}

impl MockGithub {
    fn ready() -> Arc<Self> {
        Arc::new(Self {
            repo_calls: AtomicUsize::new(0),
            branch_calls: AtomicUsize::new(0),
            repo_status: RwLock::new(StatusCode::OK),
            rate_limit_header: RwLock::new(false),
            repo_error_body: RwLock::new("github error".to_owned()),
            branch_status: RwLock::new(StatusCode::OK),
            repo_pages: RwLock::new(BTreeMap::new()),
            branch_pages: RwLock::new(BTreeMap::new()),
            raw_repo_body: RwLock::new(None),
        })
    }
}

fn test_http_client() -> reqwest::Client {
    afd_identity::direct(std::time::Duration::from_secs(5))
        .build()
        .expect("build test HTTP client")
}

async fn mock_install_repos(
    State(state): State<Arc<MockGithub>>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    state.repo_calls.fetch_add(1, Ordering::AcqRel);
    let status = *state.repo_status.read().await;
    if status != StatusCode::OK {
        let body = state.repo_error_body.read().await.clone();
        if *state.rate_limit_header.read().await {
            return (status, [("x-ratelimit-remaining", "0")], body).into_response();
        }
        return (status, body).into_response();
    }
    let raw_repo = state.raw_repo_body.read().await.clone();
    if let Some(raw) = raw_repo {
        return (StatusCode::OK, raw).into_response();
    }
    let page = params
        .get("page")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1);
    let body = state
        .repo_pages
        .read()
        .await
        .get(&page)
        .cloned()
        .unwrap_or_else(|| json!({ "repositories": [] }));
    (StatusCode::OK, axum::Json(body)).into_response()
}

async fn mock_repo_branches(
    State(state): State<Arc<MockGithub>>,
    Path((owner, name)): Path<(String, String)>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    state.branch_calls.fetch_add(1, Ordering::AcqRel);
    let status = *state.branch_status.read().await;
    if status != StatusCode::OK {
        return (status, "branch error").into_response();
    }
    let page = params
        .get("page")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1);
    let key = (format!("{owner}/{name}"), page);
    let body = state
        .branch_pages
        .read()
        .await
        .get(&key)
        .cloned()
        .unwrap_or_else(|| json!([]));
    (StatusCode::OK, axum::Json(body)).into_response()
}

async fn start_mock_github(state: Arc<MockGithub>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/installation/repositories", get(mock_install_repos))
        .route("/repos/{owner}/{name}/branches", get(mock_repo_branches))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback mock github");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });
    (format!("http://{addr}"), handle)
}

pub(super) async fn seed_github_install(
    grants: &Grants,
    vault: &Vault,
    tenant: &Uuid7,
    installation_id: u64,
    handle_json: &str,
    with_install_row: bool,
) {
    if with_install_row {
        let handle: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(handle_json).expect("handle json object");
        let grant = Grant {
            external_person_id: None,
            handle,
            install: Some(Install {
                external_account_id: installation_id.to_string(),
                claim: InstallClaim::Exclusive,
                metadata: serde_json::Map::new(),
            }),
        };
        grants
            .land(tenant, Provider::GitHub, &grant, af_core::clock::now())
            .await
            .expect("seed github grant and install");
    } else {
        let raw =
            serde_json::value::RawValue::from_string(handle_json.to_owned()).expect("raw json");
        vault
            .tenant_upsert(
                tenant,
                "github",
                &SecretBody::parse(&raw, Kind::Connection).expect("connection body"),
                af_core::clock::now(),
            )
            .await
            .expect("seed github vault secret");
    }
}

pub(super) struct Env {
    pub(super) tenant: Uuid7,
    pub(super) tenant_b: Uuid7,
    pub(super) vault: Vault,
    pub(super) grants: Grants,
    pub(super) outcome: Arc<RwLock<Outcome>>,
    pub(super) mock: Arc<MockGithub>,
    pub(super) dir: LiveGithubDirectory,
    pub(super) install_id: u64,
    server_handle: tokio::task::JoinHandle<()>,
    cleanup: OwnedRows,
}

impl Env {
    pub(super) async fn setup() -> Self {
        let lane = TestDatabase::shared();
        let db = lane.open(DbRole::Api, &[]).await;
        let tenant = mint_id();
        let tenant_b = mint_id();
        let mut cleanup = OwnedRows::new(&lane);
        cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
        cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant_b);
        let mut conn = db.acquire().await.expect("db conn");
        TenantSeed::new(&tenant)
            .insert(&mut *conn)
            .await
            .expect("tenant A");
        TenantSeed::new(&tenant_b)
            .insert(&mut *conn)
            .await
            .expect("tenant B");
        drop(conn);

        let vault = Vault::new(
            db.clone(),
            Arc::new(Kek::from_bytes([11; 32])),
            Entropy::new(),
        );
        let grants = Grants::new(vault.clone(), db.clone(), Entropy::new());
        let connectors = Apps::new(
            PlatformApp::new(vault.clone()),
            grants.clone(),
            Exchange::new(test_http_client()),
            test_http_client(),
            db,
            Entropy::new(),
        );
        let outcome = Arc::new(RwLock::new(Outcome::Ok(Minted {
            token: String::from("ghs_mock_token").into(),
            expires_at: NEVER_EXPIRES,
            rotated_refresh_token: None,
            edits_workflows: false,
        })));
        let broker = Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::new(ScriptedExchanger(Arc::clone(&outcome))),
        ));
        let mock = MockGithub::ready();
        let (base_url, server_handle) = start_mock_github(Arc::clone(&mock)).await;
        let dir = LiveGithubDirectory::new(vault.clone(), connectors, broker, test_http_client())
            .with_api_base(base_url)
            .with_max_cache_entries(1);
        let install_id: u64 = 910_000_000 + u64::from(rand_suffix(&tenant));
        Self {
            tenant,
            tenant_b,
            vault,
            grants,
            outcome,
            mock,
            dir,
            install_id,
            server_handle,
            cleanup,
        }
    }

    pub(super) async fn finish(mut self) {
        self.grants
            .forget(&self.tenant, Provider::GitHub)
            .await
            .expect("forget tenant A");
        self.grants
            .forget(&self.tenant_b, Provider::GitHub)
            .await
            .expect("forget tenant B");
        self.server_handle.abort();
        self.cleanup.finish().await.expect("cleanup rows");
    }
}

fn rand_suffix(id: &Uuid7) -> u32 {
    id.as_str().bytes().fold(0_u32, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(u32::from(b))
    }) % 10_000_000
}
