//! `GET /v1/workspaces/{w}/fleets/{f}/access` uses `Apps::access_inventory` so
//! it skips admin platform provisioning (`vault.secrets`) and reads
//! `app.mcp_servers` once while preserving catalog display names for unmatched
//! restrictions.

use super::fixture::{Fixture, SESSION};
use super::{json_body, mint, send};
use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::envelope::Sealer;
use af_crypto::secret::Kek;
use afd_api_wire::access::namespace;
use afd_app::Provider;
use afd_app::registry::test_apps::{app_entry, native_entry, publish_app};
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::Db;
use afd_db::test_util::WorkspaceSeed;
use afd_db::test_util::statements::{Window, counted_database};
use http::{Method, StatusCode};
use serde_json::json;

/// Matches `harness::FIXTURE_KEK` so `Fleet::live`'s vault opens seeded rows.
const HARNESS_KEK: [u8; 32] = [0x11; 32];

async fn seed_workspace_secret(
    db: &Db,
    workspace: &Uuid7,
    name: &str,
    meta_kind: &str,
    meta_host: Option<&str>,
    meta_shape: Option<&str>,
    body: &[u8],
) {
    let kek = Kek::from_bytes(HARNESS_KEK);
    let sealed = Sealer::new()
        .seal(&kek, &Aad::new(workspace.as_str(), name), body)
        .expect("seal workspace secret");
    sqlx::query(
        "INSERT INTO vault.secrets \
           (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, meta_host, meta_shape, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, now(), now())",
    )
    .bind(mint())
    .bind(workspace)
    .bind(name)
    .bind(sealed.wrapped_dek())
    .bind(sealed.dek_nonce().as_slice())
    .bind(sealed.dek_tag().as_slice())
    .bind(sealed.payload_nonce().as_slice())
    .bind(sealed.payload_ciphertext())
    .bind(sealed.payload_tag().as_slice())
    .bind(sealed.kek_version())
    .bind(meta_kind)
    .bind(meta_host)
    .bind(meta_shape)
    .execute(&mut *db.acquire().await.expect("conn"))
    .await
    .expect("insert workspace secret");
}

async fn seed_tenant_connection(db: &Db, tenant: &Uuid7, name: &str, body: &[u8]) {
    let kek = Kek::from_bytes(HARNESS_KEK);
    let sealed = Sealer::new()
        .seal(
            &kek,
            &Aad::tenant_secret_current(tenant.as_str(), name),
            body,
        )
        .expect("seal tenant secret");
    sqlx::query(
        "INSERT INTO vault.tenant_secrets \
           (id, tenant_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'connection', now(), now())",
    )
    .bind(mint())
    .bind(tenant)
    .bind(name)
    .bind(sealed.wrapped_dek())
    .bind(sealed.dek_nonce().as_slice())
    .bind(sealed.dek_tag().as_slice())
    .bind(sealed.payload_nonce().as_slice())
    .bind(sealed.payload_ciphertext())
    .bind(sealed.payload_tag().as_slice())
    .bind(sealed.kek_version())
    .execute(&mut *db.acquire().await.expect("conn"))
    .await
    .expect("insert tenant secret");
}

async fn seed_access_resources(f: &Fixture) -> Uuid7 {
    let admin = mint();
    WorkspaceSeed::new(&admin, &f.tenant)
        .insert(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("seed admin workspace");
    seed_workspace_secret(
        &f.db,
        &admin,
        &Provider::Pushover.app_key(),
        "platform_key",
        None,
        None,
        br#"{"token":"push-tok","subscription_code":"push-code"}"#,
    )
    .await;
    seed_workspace_secret(
        &f.db,
        &f.workspace,
        "stripe",
        "custom_secret",
        Some("api.stripe.com"),
        Some("bearer"),
        br#"{"token":"sk_test"}"#,
    )
    .await;
    seed_tenant_connection(
        &f.db,
        &f.tenant,
        "github",
        br#"{"app":"github","installation_id":42}"#,
    )
    .await;
    sqlx::query(
        "INSERT INTO app.mcp_servers \
           (id, tenant_id, name, display_name, endpoint_url, auth_kind, enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, 'docs', 'Docs MCP', 'https://docs.example.test/mcp', 'none', true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(mint())
    .bind(&f.tenant)
    .execute(&mut *f.db.acquire().await.expect("conn"))
    .await
    .expect("seed mcp server");
    admin
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn access_list_skips_platform_provisioning_and_reads_mcp_servers_once() {
    let (lane, owner) = counted_database().await;
    let _gh = publish_app(&lane, native_entry(Provider::GitHub)).await;
    let _pushover = publish_app(&lane, native_entry(Provider::Pushover)).await;
    let _attio = publish_app(&lane, app_entry("attio-mcp")).await;

    let f = Fixture::in_database(lane).await;
    let admin = seed_access_resources(&f).await;

    let scopes = ScopeSet::from_scopes(&Scope::ALL);
    let router = crate::harness::Fleet::live(f.db.clone(), f.owner.as_str(), scopes)
        .at(af_core::clock::now())
        .with_live_ownership()
        .with_platform_admin(admin)
        .with_dashboard_holding(f.owner.as_str(), scopes)
        .router();

    let created = f.create_fleet(&router, SESSION).await;
    let fleet_id = created["fleet"]["id"].as_str().expect("fleet id");
    let restrict = send(
        &router,
        Method::POST,
        &format!("{}/access-restrictions", f.fleet(fleet_id)),
        Some(SESSION),
        &json!({"namespace": namespace::VAULT, "name": "attio-mcp"}).to_string(),
    )
    .await;
    assert_eq!(restrict.status(), StatusCode::CREATED);

    let acquires_before = f.db.acquires();
    let window = Window::open(&owner).await;
    let response = send(
        &router,
        Method::GET,
        &format!("{}/access", f.fleet(fleet_id)),
        Some(SESSION),
        "",
    )
    .await;
    let ran = window.close().await;
    let acquires = f.db.acquires() - acquires_before;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    let summary: Vec<(&str, &str, &str)> = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            (
                item["name"].as_str().expect("name"),
                item["label"].as_str().expect("label"),
                item["status"].as_str().expect("status"),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("attio-mcp", "attio", "restricted"),
            ("github", "GitHub", "allowed"),
            ("docs", "Docs MCP", "allowed"),
            ("stripe", "stripe", "allowed"),
        ],
        "access::list must preserve unmatched catalog labels and connected resources: {body}"
    );
    assert_eq!(
        ran.calls_containing("app.mcp_servers"),
        1,
        "GET /access must read app.mcp_servers once (stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("vault.secrets"),
        1,
        "GET /access must read vault.secrets only for workspace secrets, never platform admin provisioning (stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        acquires,
        4,
        "GET /access should take 4 pool checkouts (ownership + restrictions + secrets + access_inventory), total_sql={} stmts={:?}",
        ran.total(),
        ran.statements()
    );

    owner.close().await;
    f.cleanup().await;
}
