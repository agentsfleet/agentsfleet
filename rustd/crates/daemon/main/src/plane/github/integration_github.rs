//! Live-Postgres + loopback mock GitHub API proofs for [`LiveGithubDirectory`].
#![expect(
    clippy::expect_used,
    reason = "integration preconditions and assertions fail loudly"
)]

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_api_tenant::services::{GithubDirectory as _, GithubDiscoveryError};
use afd_connector::{
    Connectors, Exchange, Grant, Grants, Install, InstallClaim, PlatformApp, Provider,
};
use afd_credential::credential::{Ask, Broker, Exchanger, Minted, NEVER_EXPIRES, Outcome, Retry};
use afd_credential::secrets::connector::{Connector, Registry};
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

use super::LiveGithubDirectory;

#[derive(Debug)]
struct ScriptedExchanger(Arc<RwLock<Outcome>>);

impl Exchanger for ScriptedExchanger {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn Connector,
        _ask: Ask<'a>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        Box::pin(async { self.0.read().await.clone() })
    }
}

#[derive(Debug, Default)]
struct MockGithub {
    repo_calls: AtomicUsize,
    branch_calls: AtomicUsize,
    repo_status: RwLock<StatusCode>,
    rate_limit_header: RwLock<bool>,
    repo_error_body: RwLock<String>,
    branch_status: RwLock<StatusCode>,
    repo_pages: RwLock<BTreeMap<usize, serde_json::Value>>,
    branch_pages: RwLock<BTreeMap<(String, usize), serde_json::Value>>,
    raw_repo_body: RwLock<Option<String>>,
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
    let raw_override = state.raw_repo_body.read().await.clone();
    if let Some(raw) = raw_override {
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

async fn seed_github_install(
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

struct Env {
    tenant: Uuid7,
    tenant_b: Uuid7,
    vault: Vault,
    grants: Grants,
    outcome: Arc<RwLock<Outcome>>,
    mock: Arc<MockGithub>,
    dir: LiveGithubDirectory,
    install_id: u64,
    server_handle: tokio::task::JoinHandle<()>,
    cleanup: OwnedRows,
}

impl Env {
    async fn setup() -> Self {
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
        let connectors = Connectors::new(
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

    async fn finish(mut self) {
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

#[tokio::test]
async fn live_github_directory_covers_discovery_caching_refresh_and_failures() {
    let env = Env::setup().await;
    assert_connection_and_broker_guards(&env).await;
    assert_repo_pagination_and_cache(&env).await;
    assert_branches_pagination_and_stale_404(&env).await;
    assert_installation_isolation_and_eviction(&env).await;
    assert_multipage_truncation_and_bad_origins(&env).await;
    assert_upstream_errors(&env).await;
    env.finish().await;
}

async fn assert_connection_and_broker_guards(env: &Env) {
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );
    env.dir
        .verify_repositories(&env.tenant, &[])
        .await
        .expect("empty verify succeeds");

    let token_raw =
        serde_json::value::RawValue::from_string(r#"{"token":"x"}"#.to_owned()).expect("raw");
    env.vault
        .tenant_upsert(
            &env.tenant,
            "github",
            &SecretBody::parse(&token_raw, Kind::McpToken).expect("mcp token"),
            af_core::clock::now(),
        )
        .await
        .expect("wrong kind");
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant,
        9001,
        r#"{"integration":"github"}"#,
        false,
    )
    .await;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::ReconnectRequired)
    );
    let valid_handle = format!(
        r#"{{"integration":"github","installation_id":{}}}"#,
        env.install_id
    );
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant,
        env.install_id,
        &valid_handle,
        false,
    )
    .await;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );

    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant,
        env.install_id,
        &valid_handle,
        true,
    )
    .await;
    *env.outcome.write().await = Outcome::ReconnectRequired;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::ReconnectRequired)
    );
    *env.outcome.write().await = Outcome::Unconfigured;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );
    *env.outcome.write().await = Outcome::MintFailed(Retry::Transient);
    assert!(matches!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::Unavailable(_))
    ));
    *env.outcome.write().await = Outcome::Ok(Minted {
        token: String::from("ghs_mock_token").into(),
        expires_at: NEVER_EXPIRES,
        rotated_refresh_token: None,
    });
}

async fn assert_repo_pagination_and_cache(env: &Env) {
    let mut page1_repos = Vec::new();
    for i in 0..99 {
        page1_repos.push(json!({
            "full_name": format!("acme/repo-{i:03}"),
            "default_branch": "main",
            "private": true,
            "archived": false
        }));
    }
    page1_repos.push(json!({
        "full_name": "acme/archived-repo",
        "default_branch": "main",
        "private": true,
        "archived": true
    }));
    let page2_repos = vec![
        json!({
            "full_name": "Acme/Alpha",
            "default_branch": null,
            "private": false,
            "archived": false
        }),
        json!({
            "full_name": "acme/web",
            "default_branch": "develop",
            "private": true,
            "archived": false
        }),
    ];
    {
        let mut pages = env.mock.repo_pages.write().await;
        pages.insert(
            1,
            json!({ "total_count": 102, "repositories": page1_repos }),
        );
        pages.insert(
            2,
            json!({ "total_count": 102, "repositories": page2_repos }),
        )
    };

    let first_page = env
        .dir
        .list_repositories(&env.tenant, None, None)
        .await
        .expect("list repos page 1");
    assert!(first_page.connected);
    assert_eq!(first_page.items.len(), 100);
    assert_eq!(first_page.next_cursor.as_deref(), Some("100"));
    assert_eq!(
        first_page.items.first().map(|r| r.full_name.as_str()),
        Some("Acme/Alpha")
    );
    assert_eq!(
        first_page.items.first().map(|r| r.default_branch.as_str()),
        Some("main")
    );
    assert!(
        !first_page
            .items
            .iter()
            .any(|r| r.full_name.contains("archived"))
    );
    let calls_after_first = env.mock.repo_calls.load(Ordering::Acquire);
    assert_eq!(calls_after_first, 2);

    let second_page = env
        .dir
        .list_repositories(&env.tenant, Some("100"), None)
        .await
        .expect("list repos page 2");
    assert_eq!(second_page.items.len(), 1);
    assert_eq!(
        second_page.items.first().map(|r| r.full_name.as_str()),
        Some("acme/web")
    );
    assert!(second_page.next_cursor.is_none());
    let filtered = env
        .dir
        .list_repositories(&env.tenant, None, Some("WEB"))
        .await
        .expect("filtered repos");
    assert_eq!(filtered.items.len(), 1);
    assert_eq!(
        env.mock.repo_calls.load(Ordering::Acquire),
        calls_after_first
    );
}

async fn assert_branches_pagination_and_stale_404(env: &Env) {
    let mut b_page1 = Vec::new();
    for i in 0..99 {
        b_page1.push(json!({ "name": format!("feat/{i:03}") }));
    }
    b_page1.push(json!({ "name": "develop" }));
    {
        let mut bpages = env.mock.branch_pages.write().await;
        bpages.insert(("acme/web".to_owned(), 1), json!(b_page1));
        bpages.insert(
            ("acme/web".to_owned(), 2),
            json!([{ "name": "release/v2" }]),
        )
    };
    let branches_p1 = env
        .dir
        .list_branches(&env.tenant, "acme", "web", None)
        .await
        .expect("branches p1");
    assert_eq!(branches_p1.default_branch.as_deref(), Some("develop"));
    assert_eq!(
        branches_p1.items.first().map(String::as_str),
        Some("develop")
    );
    assert_eq!(branches_p1.next_cursor.as_deref(), Some("2"));
    let branches_p2 = env
        .dir
        .list_branches(&env.tenant, "acme", "web", Some("2"))
        .await
        .expect("branches p2");
    assert_eq!(branches_p2.items, vec!["release/v2".to_owned()]);
    assert!(branches_p2.next_cursor.is_none());

    // A 404 from GitHub on a cached repo returns UnauthorizedRepository and invalidates the cache.
    *env.mock.branch_status.write().await = StatusCode::NOT_FOUND;
    assert_eq!(
        env.dir
            .list_branches(&env.tenant, "acme", "web", None)
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/web".to_owned()
        ))
    );
    *env.mock.branch_status.write().await = StatusCode::OK;
    let calls_before_refetch = env.mock.repo_calls.load(Ordering::Acquire);
    env.dir
        .list_repositories(&env.tenant, None, None)
        .await
        .expect("cache invalidated after branch 404 refetches cleanly");
    assert!(env.mock.repo_calls.load(Ordering::Acquire) > calls_before_refetch);
}

async fn assert_installation_isolation_and_eviction(env: &Env) {
    let calls_before = env.mock.repo_calls.load(Ordering::Acquire);
    assert_eq!(
        env.dir
            .list_branches(&env.tenant, "acme", "secret", None)
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/secret".to_owned()
        ))
    );
    env.dir
        .verify_repositories(&env.tenant, &["ACME/WEB".to_owned()])
        .await
        .expect("authorized repo case-insensitive");
    // Uninstalled public or unknown repositories are rejected strictly from the
    // installation inventory without making unthrottled per-repo GitHub API calls.
    assert_eq!(
        env.dir
            .verify_repositories(&env.tenant, &["torvalds/linux".to_owned()])
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "torvalds/linux".to_owned()
        ))
    );
    assert_eq!(env.mock.repo_calls.load(Ordering::Acquire), calls_before);

    let install_b = env.install_id + 1;
    let handle_b = format!(r#"{{"integration":"github","installation_id":{install_b}}}"#);
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant_b,
        install_b,
        &handle_b,
        true,
    )
    .await;
    env.dir
        .list_repositories(&env.tenant_b, None, None)
        .await
        .expect("tenant B evicts tenant A under cap 1");
    assert_eq!(
        env.dir
            .verify_repositories(&env.tenant, &["acme/still-missing".to_owned()])
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/still-missing".to_owned()
        ))
    );
    assert_eq!(
        env.dir
            .list_branches(&env.tenant, "acme", "never-there", None)
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/never-there".to_owned()
        ))
    );
}

async fn assert_upstream_errors(env: &Env) {
    for (status, rate_limit_header, body, expected_reconnect) in [
        (StatusCode::UNAUTHORIZED, false, "bad credentials", true),
        (StatusCode::FORBIDDEN, false, "revoked installation", true),
        (StatusCode::FORBIDDEN, true, "rate limited", false),
        (
            StatusCode::FORBIDDEN,
            false,
            r#"{"message":"You have exceeded a secondary rate limit."}"#,
            false,
        ),
        (StatusCode::TOO_MANY_REQUESTS, false, "slow down", false),
        (StatusCode::INTERNAL_SERVER_ERROR, false, "boom", false),
    ] {
        // Use a fresh installation_id on tenant_b so each error case forces a cold miss.
        let fresh_install = env.install_id
            + 100
            + u64::from(status.as_u16())
            + u64::from(rate_limit_header)
            + u64::from(body.contains("secondary")) * 10;
        let fresh_handle =
            format!(r#"{{"integration":"github","installation_id":{fresh_install}}}"#);
        seed_github_install(
            &env.grants,
            &env.vault,
            &env.tenant_b,
            fresh_install,
            &fresh_handle,
            true,
        )
        .await;
        *env.mock.repo_status.write().await = status;
        *env.mock.rate_limit_header.write().await = rate_limit_header;
        *env.mock.repo_error_body.write().await = body.to_owned();
        let err = env
            .dir
            .list_repositories(&env.tenant_b, None, None)
            .await
            .expect_err("upstream error");
        if expected_reconnect {
            assert_eq!(err, GithubDiscoveryError::ReconnectRequired, "{body}");
        } else {
            assert!(
                matches!(err, GithubDiscoveryError::Unavailable(_)),
                "{err:?} for {body}"
            );
        }
    }
    *env.mock.repo_status.write().await = StatusCode::FORBIDDEN;
    *env.mock.rate_limit_header.write().await = false;
    *env.mock.repo_error_body.write().await = "x".repeat(20 * 1024);
    assert_eq!(
        env.dir.list_repositories(&env.tenant_b, None, None).await,
        Err(GithubDiscoveryError::ReconnectRequired)
    );
    *env.mock.repo_status.write().await = StatusCode::OK;
    *env.mock.raw_repo_body.write().await = Some("not-json".to_owned());
    assert!(matches!(
        env.dir.list_repositories(&env.tenant_b, None, None).await,
        Err(GithubDiscoveryError::Unavailable(_))
    ));
    *env.mock.raw_repo_body.write().await = Some("x".repeat(2 * 1024 * 1024 + 64));
    assert!(matches!(
        env.dir.list_repositories(&env.tenant_b, None, None).await,
        Err(GithubDiscoveryError::Unavailable(_))
    ));
}

async fn assert_multipage_truncation_and_bad_origins(env: &Env) {
    // 100 repos on page 1 + total_count > 5,000 triggers truncation warning and
    // sliding-window JoinSet pagination across pages 2..=50.
    let page1_repos: Vec<serde_json::Value> = (0..100)
        .map(|i| json!({"full_name": format!("mega/repo-{i:03}"), "default_branch": "main", "private": true, "archived": false}))
        .collect();
    {
        let mut pages = env.mock.repo_pages.write().await;
        pages.clear();
        pages.insert(1, json!({"total_count": 5500, "repositories": page1_repos}));
        for page in 2..=50 {
            pages.insert(
                page,
                json!({"total_count": 5500, "repositories": [{"full_name": format!("mega/p-{page:02}"), "default_branch": "main", "private": false, "archived": false}]}),
            );
        }
    }
    let big_install = env.install_id + 500;
    let big_handle = format!(r#"{{"integration":"github","installation_id":{big_install}}}"#);
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant_b,
        big_install,
        &big_handle,
        true,
    )
    .await;
    let page = env
        .dir
        .list_repositories(&env.tenant_b, None, Some("mega/p-50"))
        .await
        .expect("50-page refresh succeeds");
    assert_eq!(page.items.len(), 1);

    // Invalid and unreachable API bases classify cleanly as Unavailable.
    for bad_base in ["not-a-url", "data:text/plain,hi", "http://127.0.0.1:1"] {
        let bad_dir = env
            .dir
            .clone()
            .with_max_cache_entries(1)
            .with_api_base(bad_base);
        let err = bad_dir
            .list_repositories(&env.tenant_b, None, None)
            .await
            .expect_err("bad api base fails");
        assert!(
            matches!(err, GithubDiscoveryError::Unavailable(_)),
            "{bad_base}: {err:?}"
        );
    }
}

fn rand_suffix(id: &Uuid7) -> u32 {
    id.as_str().bytes().fold(0_u32, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(u32::from(b))
    }) % 10_000_000
}
