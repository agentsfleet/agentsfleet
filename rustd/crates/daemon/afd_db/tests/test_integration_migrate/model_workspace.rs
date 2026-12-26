//! Fresh-schema model ownership survives deletion of its credential workspace.

use af_core::id::Uuid7;
use afd_db::test_util::{TenantSeed, WorkspaceSeed, mint_id};

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_credential_workspace_retains_the_model_and_selection() {
    let (database, db) = migrated().await;
    let mut connection = db.acquire().await.expect("workspace fixture connection");
    let (tenant, workspace, entry) = selected_model(&mut connection).await;
    WorkspaceSeed::new(&mint_id(), &tenant)
        .insert(&mut *connection)
        .await
        .expect("another workspace remains available");

    sqlx::query("DELETE FROM identity.workspaces WHERE id=$1")
        .bind(&workspace)
        .execute(&mut *connection)
        .await
        .expect("workspace deletion retains model history");
    let retained: (Option<Uuid7>, Option<Uuid7>, Uuid7) = sqlx::query_as(
        "SELECT m.workspace_id, m.secret_id, m.id FROM model.tenant_models m
         WHERE m.id=$1 AND m.selected",
    )
    .bind(&entry)
    .fetch_one(&mut *connection)
    .await
    .expect("the original model and selection remain readable");
    assert_eq!(
        retained,
        (None, None, entry),
        "a removed credential source clears both workspace_id and secret_id and never retargets"
    );
    drop(connection);
    db.close().await;
    database.cleanup().await;
}

async fn selected_model(connection: &mut PgConnection) -> (Uuid7, Uuid7, Uuid7) {
    let (tenant, workspace, secret, entry) = (mint_id(), mint_id(), mint_id(), mint_id());
    TenantSeed::new(&tenant)
        .insert(&mut *connection)
        .await
        .expect("the account seeds");
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *connection)
        .await
        .expect("the credential workspace seeds");
    sqlx::query(
        "INSERT INTO vault.secrets
         (id, workspace_id, key_name, kek_version, dek_ciphertext, dek_nonce, dek_tag,
          secret_nonce, secret_ciphertext, secret_tag, meta_kind, created_at, updated_at)
         VALUES ($1, $2, 'key', 1, '\\x00'::bytea, '\\x00'::bytea, '\\x00'::bytea,
                 '\\x00'::bytea, '\\x00'::bytea, '\\x00'::bytea, 'provider_key', now(), now())",
    )
    .bind(&secret)
    .bind(&workspace)
    .execute(&mut *connection)
    .await
    .expect("the credential secret seeds");
    sqlx::query(
        "INSERT INTO model.tenant_models
         (id, tenant_id, workspace_id, model_name, secret_id, selected, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, true, now(), now())",
    )
    .bind(&entry)
    .bind(&tenant)
    .bind(&workspace)
    .bind("model")
    .bind(&secret)
    .execute(&mut *connection)
    .await
    .expect("the account stores and selects a model with its credential workspace");
    (tenant, workspace, entry)
}
