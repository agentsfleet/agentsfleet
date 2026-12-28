//! `Apps::catalogue` runs sequentially on one pool connection (`RULE CNX`), and
//! `Apps::access_inventory` skips deployment provisioning (`vault.secrets`) and
//! reads `app.mcp_servers` once.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::entropy::Entropy;
use af_crypto::envelope::Sealer;
use af_crypto::secret::Kek;
use afd_app::registry::test_apps::{app_entry, native_entry, publish_app};
use afd_app::{Apps, Exchange, Grants, PlatformApp, Provider};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::Vault;
use serde_json::json;

const FIXTURE_KEK_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

async fn seal_workspace_secret(
    db: &Db,
    workspace: &Uuid7,
    name: &str,
    meta_kind: &str,
    body: &[u8],
) {
    let kek = Kek::from_hex(FIXTURE_KEK_HEX).expect("valid fixture KEK");
    let sealed = Sealer::new()
        .seal(&kek, &Aad::new(workspace.as_str(), name), body)
        .expect("seals");
    let mut conn = db.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO vault.secrets \
           (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), now()) \
         ON CONFLICT (workspace_id, key_name) DO UPDATE SET \
           dek_ciphertext = EXCLUDED.dek_ciphertext, \
           dek_nonce = EXCLUDED.dek_nonce, \
           dek_tag = EXCLUDED.dek_tag, \
           secret_nonce = EXCLUDED.secret_nonce, \
           secret_ciphertext = EXCLUDED.secret_ciphertext, \
           secret_tag = EXCLUDED.secret_tag, \
           kek_version = EXCLUDED.kek_version, \
           meta_kind = EXCLUDED.meta_kind, \
           updated_at = now()",
    )
    .bind(mint_id())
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
    .execute(&mut *conn)
    .await
    .expect("seed workspace secret");
}

async fn seal_tenant_secret(db: &Db, tenant: &Uuid7, name: &str, body: &[u8]) {
    let kek = Kek::from_hex(FIXTURE_KEK_HEX).expect("valid fixture KEK");
    let sealed = Sealer::new()
        .seal(
            &kek,
            &Aad::tenant_secret_current(tenant.as_str(), name),
            body,
        )
        .expect("seals");
    let mut conn = db.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO vault.tenant_secrets \
           (id, tenant_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'connection', now(), now())",
    )
    .bind(mint_id())
    .bind(tenant)
    .bind(name)
    .bind(sealed.wrapped_dek())
    .bind(sealed.dek_nonce().as_slice())
    .bind(sealed.dek_tag().as_slice())
    .bind(sealed.payload_nonce().as_slice())
    .bind(sealed.payload_ciphertext())
    .bind(sealed.payload_tag().as_slice())
    .bind(sealed.kek_version())
    .execute(&mut *conn)
    .await
    .expect("seed tenant secret");
}

#[expect(
    clippy::disallowed_methods,
    reason = "fixture Apps never makes outbound HTTP calls"
)]
fn build_apps(db: &Db, admin: &Uuid7) -> Apps {
    let kek = Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("valid fixture KEK"));
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    let client = reqwest::Client::new();
    Apps::new(
        PlatformApp::new(vault.clone()),
        Grants::new(vault, db.clone(), Entropy::new()),
        Exchange::new(client.clone()),
        client,
        db.clone(),
        Entropy::new(),
    )
    .with_platform_admin(Some(admin.clone()))
}

async fn seed_catalogue_fixture(lane: &TestDatabase, db: &Db) -> (Uuid7, Uuid7) {
    let (tenant, admin, workspace) = (mint_id(), mint_id(), mint_id());
    let mut conn = db.acquire().await.expect("conn");
    TenantSeed::new(&tenant)
        .name("catalogue-cost")
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&admin, &tenant)
        .insert(&mut *conn)
        .await
        .expect("admin workspace");
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    drop(conn);

    let _slack = publish_app(lane, native_entry(Provider::Slack)).await;
    let _pushover = publish_app(lane, native_entry(Provider::Pushover)).await;
    let _linear = publish_app(lane, native_entry(Provider::Linear)).await;
    let attio = publish_app(lane, app_entry("attio-mcp")).await;
    let attio_resource = attio.mcp_resource().expect("hosted resource");

    seal_workspace_secret(
        db,
        &admin,
        &Provider::Slack.app_key(),
        "platform_key",
        br#"{"client_id":"cid","client_secret":"csec"}"#,
    )
    .await;
    seal_workspace_secret(
        db,
        &admin,
        &Provider::Pushover.app_key(),
        "platform_key",
        br#"{"token":"push-tok","subscription_code":"push-code"}"#,
    )
    .await;
    seal_tenant_secret(db, &tenant, "slack", br#"{"bot_token":"xoxb-test"}"#).await;
    seal_tenant_secret(db, &tenant, "attio-mcp", br#"{"access_token":"attio-tok"}"#).await;

    let mut conn = db.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO app.connections (id, provider, external_account_id, tenant_id, metadata, created_at, updated_at) \
         VALUES ($1, 'slack', 'T123', $2, $3, now(), now())",
    )
    .bind(mint_id())
    .bind(&tenant)
    .bind(json!({"team_name": "Support"}))
    .execute(&mut *conn)
    .await
    .expect("slack install");
    sqlx::query(
        "INSERT INTO app.mcp_servers \
           (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES \
           ($1, $2, 'attio-mcp', 'Attio', $3, 'bearer_secret', 'attio-mcp', true, '{}'::jsonb, 1, now(), now()), \
           ($4, $2, 'docs', 'Docs MCP', 'https://docs.example.test/mcp', 'none', NULL, true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(mint_id())
    .bind(&tenant)
    .bind(attio_resource)
    .bind(mint_id())
    .execute(&mut *conn)
    .await
    .expect("mcp servers");
    (tenant, admin)
}

async fn assert_catalogue_single_connection(
    db: &Db,
    owner: &Db,
    apps: &Apps,
    admin: &Uuid7,
    tenant: &Uuid7,
) {
    let acq_before = db.acquires();
    let window = Window::open(owner).await;
    let rows = apps
        .catalogue(Some(admin), tenant)
        .await
        .expect("catalogue reads");
    let ran = window.close().await;
    assert_eq!(
        db.acquires() - acq_before,
        1,
        "Apps::catalogue must hold one connection across apps + provisioned + pushover + connections (stmts={:?})",
        ran.statements()
    );
    let by_id = |id: &str| rows.iter().find(|row| row.app.id == id).expect("app row");
    assert!(by_id("slack").configured && by_id("slack").connected);
    assert_eq!(by_id("slack").label.as_deref(), Some("Support"));
    assert!(by_id("pushover").configured && !by_id("pushover").connected);
    assert!(!by_id("linear").configured && !by_id("linear").connected);
    assert!(!by_id("attio-mcp").configured && by_id("attio-mcp").connected);

    seal_workspace_secret(
        db,
        admin,
        &Provider::Pushover.app_key(),
        "platform_key",
        br#"{"token":"push-tok"}"#,
    )
    .await;
    let acq_before = db.acquires();
    let rows = apps
        .catalogue(Some(admin), tenant)
        .await
        .expect("catalogue reads with incomplete pushover");
    assert_eq!(db.acquires() - acq_before, 1);
    assert!(
        !rows
            .iter()
            .find(|row| row.app.id == "pushover")
            .expect("pushover")
            .configured
    );

    let acq_before = db.acquires();
    let window = Window::open(owner).await;
    let rows = apps.catalogue(None, tenant).await.expect("catalogue none");
    let ran = window.close().await;
    assert_eq!(db.acquires() - acq_before, 1);
    assert_eq!(ran.calls_containing("vault.secrets"), 0);
    assert!(rows.iter().all(|row| !row.configured));
}

async fn assert_access_inventory_cost(db: &Db, owner: &Db, apps: &Apps, tenant: &Uuid7) {
    let acq_before = db.acquires();
    let window = Window::open(owner).await;
    let (catalogue, mcp_servers) = apps
        .access_inventory(tenant)
        .await
        .expect("access_inventory reads");
    let ran = window.close().await;

    assert_eq!(
        db.acquires() - acq_before,
        1,
        "Apps::access_inventory must take 1 acquire (stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("vault.secrets"),
        0,
        "Apps::access_inventory must skip platform provisioning (stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("app.mcp_servers"),
        1,
        "Apps::access_inventory must read app.mcp_servers once (stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.total(),
        4,
        "Apps::access_inventory runs catalog + mcp_servers + connections + tenant_secrets (stmts={:?})",
        ran.statements()
    );
    assert!(
        catalogue
            .iter()
            .find(|row| row.app.id == "slack")
            .expect("slack")
            .connected
    );
    assert!(
        catalogue
            .iter()
            .find(|row| row.app.id == "attio-mcp")
            .expect("attio-mcp")
            .connected
    );
    assert_eq!(mcp_servers.len(), 2);
}

#[tokio::test]
async fn catalogue_takes_one_acquire_and_access_inventory_skips_provisioned_and_duplicate_mcp_read()
{
    let (lane, owner) = counted_database().await;
    let db = lane.open(DbRole::Api, &[]).await;
    let (tenant, admin) = seed_catalogue_fixture(&lane, &db).await;
    let apps = build_apps(&db, &admin);

    assert_catalogue_single_connection(&db, &owner, &apps, &admin, &tenant).await;
    assert_access_inventory_cost(&db, &owner, &apps, &tenant).await;

    db.close().await;
    owner.close().await;
    lane.cleanup().await;
}
