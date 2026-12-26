//! Dimension 5.2 (`M265_002` S15): `model.tenant_models (secret_id, workspace_id)`
//! foreign key refuses direct deletion of in-use secrets in 1 RT (SQLSTATE `23503`)
//! while workspace deletion cascades `vault.secrets` and nulls `(workspace_id, secret_id)`.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions fail the test loudly"
)]

use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_crypto::{entropy::Entropy, secret::Kek};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::constraint::violates_foreign_key;
use afd_db::test_util::statements::{Window, counted_database, transactions_begun};
use afd_db::test_util::{TenantSeed, WorkspaceSeed, mint_id};
use afd_vault::{Directory, Kind, Vault};

use crate::support::{MINTED_AT, body, named};

const PROVIDER_KEY: &str = r#"{"provider":"anthropic","api_key":"sk-live"}"#;
const MODEL_ID: &str = "claude-opus-5";
const SECRET_KEY: &str = "fk-guarded";

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_secret_fk_refuses_in_use_and_allows_workspace_delete() {
    let (database, owner) = counted_database().await;
    let db = database.open(DbRole::Api, &[]).await;
    let (tenant, workspace, other_workspace, entry) = (mint_id(), mint_id(), mint_id(), mint_id());
    seed_workspaces(&db, &tenant, &workspace, &other_workspace).await;
    let secret_id = seed_secret(&db, &workspace).await;

    assert_cross_workspace_rejected(&db, &tenant, &other_workspace, &secret_id).await;
    seed_entry(&db, &entry, &tenant, &workspace, &secret_id).await;
    assert_in_use_delete_fails_in_one_rt(&db, &owner, &workspace).await;
    assert_unreferenced_delete_runs_in_one_rt(&db, &owner, &other_workspace).await;
    assert_workspace_delete_nulls_pair(&db, &workspace, &entry).await;

    db.close().await;
    owner.close().await;
    database.cleanup().await;
}

async fn seed_workspaces(db: &Db, tenant: &Uuid7, workspace: &Uuid7, other: &Uuid7) {
    let mut conn = db.acquire().await.expect("an API connection");
    TenantSeed::new(tenant)
        .insert(&mut *conn)
        .await
        .expect("tenant seeds");
    WorkspaceSeed::new(workspace, tenant)
        .insert(&mut *conn)
        .await
        .expect("workspace seeds");
    WorkspaceSeed::new(other, tenant)
        .insert(&mut *conn)
        .await
        .expect("second workspace seeds");
}

async fn seed_secret(db: &Db, workspace: &Uuid7) -> Uuid7 {
    let kek = Arc::new(
        Kek::from_hex("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff")
            .expect("fixture kek"),
    );
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    vault
        .create(
            workspace,
            &named(SECRET_KEY),
            &body(Kind::ProviderKey, PROVIDER_KEY),
            MINTED_AT,
        )
        .await
        .expect("secret seeds");
    sqlx::query_scalar("SELECT id FROM vault.secrets WHERE workspace_id = $1 AND key_name = $2")
        .bind(workspace)
        .bind(SECRET_KEY)
        .fetch_one(&mut *db.acquire().await.expect("an API connection"))
        .await
        .expect("secret id reads")
}

async fn assert_cross_workspace_rejected(
    db: &Db,
    tenant: &Uuid7,
    other_workspace: &Uuid7,
    secret_id: &Uuid7,
) {
    let err = sqlx::query(
        "INSERT INTO model.tenant_models \
           (id, tenant_id, model_name, secret_id, workspace_id, selected, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, false, now(), now())",
    )
    .bind(mint_id())
    .bind(tenant)
    .bind(MODEL_ID)
    .bind(secret_id)
    .bind(other_workspace)
    .execute(&mut *db.acquire().await.expect("an API connection"))
    .await
    .expect_err("cross-workspace secret_id must violate fk_tenant_models_secret");
    assert!(
        violates_foreign_key(&err, "fk_tenant_models_secret"),
        "unexpected error: {err}"
    );
}

async fn seed_entry(db: &Db, entry: &Uuid7, tenant: &Uuid7, workspace: &Uuid7, secret_id: &Uuid7) {
    sqlx::query(
        "INSERT INTO model.tenant_models \
           (id, tenant_id, model_name, secret_id, workspace_id, selected, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, true, now(), now())",
    )
    .bind(entry)
    .bind(tenant)
    .bind(MODEL_ID)
    .bind(secret_id)
    .bind(workspace)
    .execute(&mut *db.acquire().await.expect("an API connection"))
    .await
    .expect("same-workspace model entry inserts");
}

async fn assert_in_use_delete_fails_in_one_rt(db: &Db, owner: &Db, workspace: &Uuid7) {
    let directory = Directory::new(db.clone());
    let tx_before = transactions_begun(owner).await;
    let window = Window::open(owner).await;
    let refused = directory
        .delete(workspace, &named(SECRET_KEY))
        .await
        .expect_err("in-use secret must refuse deletion via fk_tenant_models_secret");
    let ran = window.close().await;
    let tx_after = transactions_begun(owner).await;
    assert_eq!(
        refused.code(),
        error_code::SECRET_REFERENCED_BY_MODEL_ENTRIES
    );
    assert!(refused.is_still_referenced());
    // `pg_stat_statements` records only completed statements; 0 completed calls
    // proves zero preparatory SELECT/LOCK queries ran before the single DELETE
    // aborted with SQLSTATE 23503.
    assert_eq!(
        ran.total(),
        0,
        "in-use secret delete must run no preparatory statements before 23503: {:?}",
        ran.statements()
    );
    assert_eq!(
        tx_after.saturating_sub(tx_before),
        0,
        "autocommit secret delete opens 0 explicit transactions"
    );
}

async fn assert_unreferenced_delete_runs_in_one_rt(db: &Db, owner: &Db, workspace: &Uuid7) {
    let _free = seed_secret(db, workspace).await;
    let directory = Directory::new(db.clone());
    let tx_before = transactions_begun(owner).await;
    let window = Window::open(owner).await;
    let removed = directory
        .delete(workspace, &named(SECRET_KEY))
        .await
        .expect("unreferenced secret deletes cleanly");
    let ran = window.close().await;
    let tx_after = transactions_begun(owner).await;
    assert_eq!(removed, afd_vault::Deleted::Removed);
    assert_eq!(
        ran.total(),
        1,
        "unreferenced secret delete must run in 1 RT: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("DELETE FROM vault.secrets"),
        1,
        "the single statement must be DELETE FROM vault.secrets: {:?}",
        ran.statements()
    );
    assert_eq!(
        tx_after.saturating_sub(tx_before),
        0,
        "autocommit secret delete opens 0 explicit transactions"
    );
}

async fn assert_workspace_delete_nulls_pair(db: &Db, workspace: &Uuid7, entry: &Uuid7) {
    sqlx::query("DELETE FROM identity.workspaces WHERE id = $1")
        .bind(workspace)
        .execute(&mut *db.acquire().await.expect("an API connection"))
        .await
        .expect("workspace deletion must succeed and null (workspace_id, secret_id)");
    let retained: (Option<Uuid7>, Option<Uuid7>) =
        sqlx::query_as("SELECT workspace_id, secret_id FROM model.tenant_models WHERE id = $1")
            .bind(entry)
            .fetch_one(&mut *db.acquire().await.expect("an API connection"))
            .await
            .expect("model history row survives workspace deletion");
    assert_eq!(
        retained,
        (None, None),
        "workspace deletion nulls both workspace_id and secret_id"
    );
}
