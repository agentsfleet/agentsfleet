//! Organization-scoped secrets (`vault.tenant_secrets`) against live Postgres:
//! tenant isolation, cross-tenant AAD transplant refusal, batch/shared loads,
//! locked rewrites, listings, existence probes, and deletion.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::error_code;
use af_core::id::Uuid7;
use afd_db::test_util::{TenantSeed, mint_id};
use afd_vault::tenant::mcp_token_key;
use afd_vault::{Kind, Rewritten};
use sqlx::{Acquire as _, Row as _};

use crate::support::{Lane, MINTED_AT, body};

const KEY: &str = "github";
const TENANT_A_CONN: &str = r#"{"integration":"github","installation_id":101}"#;
const TENANT_B_CONN: &str = r#"{"integration":"github","installation_id":202}"#;
const TENANT_A_ROTATED: &str = r#"{"integration":"github","installation_id":303}"#;

async fn seed_second_tenant(lane: &Lane) -> Uuid7 {
    let other = mint_id();
    let mut conn = lane.pool.acquire().await.expect("db conn");
    TenantSeed::new(&other)
        .insert(&mut *conn)
        .await
        .expect("seed second tenant");
    other
}

#[tokio::test(flavor = "multi_thread")]
async fn tenant_secrets_isolate_organizations_and_refuse_aad_transplants() {
    let lane = Lane::create().await;
    let other_tenant = seed_second_tenant(&lane).await;
    let mcp_key = mcp_token_key(&mint_id());
    assert!(mcp_key.starts_with("mcp:"));

    seed_initial_rows(&lane, &other_tenant, &mcp_key).await;
    assert_reads_lists_and_batches(&lane, &other_tenant, &mcp_key).await;
    assert_rewrites(&lane, &other_tenant).await;
    assert_aad_transplant_unplaceable_and_delete(&lane, &other_tenant).await;

    sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
        .bind(&other_tenant)
        .execute(&mut *lane.pool.acquire().await.expect("db conn"))
        .await
        .expect("cleanup second tenant");
    lane.cleanup().await;
}

async fn seed_initial_rows(lane: &Lane, other_tenant: &Uuid7, mcp_key: &str) {
    lane.vault
        .tenant_upsert(
            &lane.tenant,
            KEY,
            &body(Kind::Connection, TENANT_A_CONN),
            MINTED_AT,
        )
        .await
        .expect("upsert tenant A connection");
    lane.vault
        .tenant_upsert(
            &lane.tenant,
            mcp_key,
            &body(Kind::McpToken, r#"{"token":"tok_tenant_a"}"#),
            MINTED_AT,
        )
        .await
        .expect("upsert tenant A mcp token");
    lane.vault
        .tenant_upsert(
            other_tenant,
            KEY,
            &body(Kind::Connection, TENANT_B_CONN),
            MINTED_AT,
        )
        .await
        .expect("upsert tenant B connection");
}

async fn assert_reads_lists_and_batches(lane: &Lane, other_tenant: &Uuid7, mcp_key: &str) {
    let opened_a = lane
        .vault
        .tenant_load_with_kind(&lane.tenant, KEY)
        .await
        .expect("load A")
        .expect("row A");
    assert_eq!(opened_a.kind, Kind::Connection);
    assert_eq!(opened_a.bytes.expose(), TENANT_A_CONN.as_bytes());
    let opened_b = lane
        .vault
        .tenant_load_with_kind(other_tenant, KEY)
        .await
        .expect("load B")
        .expect("row B");
    assert_eq!(opened_b.bytes.expose(), TENANT_B_CONN.as_bytes());
    assert!(
        lane.vault
            .tenant_load_with_kind(other_tenant, mcp_key)
            .await
            .expect("missing in B")
            .is_none()
    );

    assert_eq!(
        lane.vault
            .tenant_list_names_by_kind(&lane.tenant, Kind::McpToken)
            .await
            .expect("list mcp tokens"),
        vec![mcp_key.to_owned()]
    );
    assert_eq!(
        lane.vault
            .tenant_list_names_by_kind(other_tenant, Kind::McpToken)
            .await
            .expect("list B mcp tokens"),
        Vec::<String>::new()
    );
    assert!(
        lane.vault
            .tenant_exists_with_kind(&lane.tenant, KEY, Kind::Connection)
            .await
            .expect("exists true")
    );
    assert!(
        !lane
            .vault
            .tenant_exists_with_kind(&lane.tenant, KEY, Kind::McpToken)
            .await
            .expect("wrong kind false")
    );

    assert!(
        lane.vault
            .tenant_load_many_with_kind(&lane.tenant, &[])
            .await
            .expect("empty batch")
            .is_empty()
    );
    let batch = lane
        .vault
        .tenant_load_many_with_kind(&lane.tenant, &[KEY.to_owned(), "absent".to_owned()])
        .await
        .expect("populated batch");
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch.get(KEY).map(|o| o.bytes.expose()),
        Some(TENANT_A_CONN.as_bytes())
    );

    let mut conn = lane.pool.acquire().await.expect("db conn");
    let mut tx = conn.begin().await.expect("begin tx");
    assert_eq!(
        lane.vault
            .tenant_open_shared_on(&mut tx, &lane.tenant, &[])
            .await
            .expect("empty shared")
            .len(),
        0
    );
    let shared = lane
        .vault
        .tenant_open_shared_on(&mut tx, &lane.tenant, &[KEY.to_owned(), mcp_key.to_owned()])
        .await
        .expect("populated shared");
    assert_eq!(shared.len(), 2);
    tx.commit().await.expect("commit tx");
}

async fn assert_rewrites(lane: &Lane, other_tenant: &Uuid7) {
    assert_eq!(
        lane.vault
            .tenant_rewrite::<&str>(&lane.tenant, "missing", |_| Ok(None))
            .await
            .expect("absent"),
        Ok(Rewritten::Absent)
    );
    assert_eq!(
        lane.vault
            .tenant_rewrite::<&str>(&lane.tenant, KEY, |_| Ok(None))
            .await
            .expect("kept"),
        Ok(Rewritten::Kept)
    );
    assert_eq!(
        lane.vault
            .tenant_rewrite::<&str>(&lane.tenant, KEY, |_| Err("nope"))
            .await
            .expect("refused"),
        Err("nope")
    );
    let mismatch = lane
        .vault
        .tenant_rewrite::<&str>(&lane.tenant, KEY, |_| {
            Ok(Some(body(Kind::McpToken, r#"{"token":"wrong_kind"}"#)))
        })
        .await
        .expect_err("kind mismatch refused");
    assert!(mismatch.is_kind_mismatch());
    assert_eq!(
        lane.vault
            .tenant_rewrite::<&str>(&lane.tenant, KEY, |_| {
                Ok(Some(body(Kind::Connection, TENANT_A_ROTATED)))
            })
            .await
            .expect("replaced"),
        Ok(Rewritten::Replaced)
    );
    assert_eq!(
        lane.vault
            .tenant_load_with_kind(&lane.tenant, KEY)
            .await
            .expect("reloaded A")
            .expect("row A")
            .bytes
            .expose(),
        TENANT_A_ROTATED.as_bytes()
    );
    assert_eq!(
        lane.vault
            .tenant_load_with_kind(other_tenant, KEY)
            .await
            .expect("B untouched")
            .expect("row B")
            .bytes
            .expose(),
        TENANT_B_CONN.as_bytes()
    );
}

async fn assert_aad_transplant_unplaceable_and_delete(lane: &Lane, other_tenant: &Uuid7) {
    let mut conn = lane.pool.acquire().await.expect("db conn");
    let row = sqlx::query(
        "SELECT dek_ciphertext, dek_nonce, dek_tag, secret_nonce, secret_ciphertext, secret_tag, kek_version \
           FROM vault.tenant_secrets WHERE tenant_id = $1 AND key_name = $2",
    )
    .bind(&lane.tenant)
    .bind(KEY)
    .fetch_one(&mut *conn)
    .await
    .expect("read sealed columns");
    sqlx::query(
        "INSERT INTO vault.tenant_secrets \
           (id, tenant_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, created_at, updated_at) \
         VALUES ($1, $2, 'stolen', $3, $4, $5, $6, $7, $8, $9, 'connection', now(), now())",
    )
    .bind(mint_id())
    .bind(other_tenant)
    .bind(row.try_get::<Vec<u8>, _>(0).expect("dek"))
    .bind(row.try_get::<Vec<u8>, _>(1).expect("dek_nonce"))
    .bind(row.try_get::<Vec<u8>, _>(2).expect("dek_tag"))
    .bind(row.try_get::<Vec<u8>, _>(3).expect("secret_nonce"))
    .bind(row.try_get::<Vec<u8>, _>(4).expect("secret_ct"))
    .bind(row.try_get::<Vec<u8>, _>(5).expect("secret_tag"))
    .bind(row.try_get::<i32, _>(6).expect("kek_version"))
    .execute(&mut *conn)
    .await
    .expect("plant transplanted row");
    drop(conn);
    assert!(
        lane.vault
            .tenant_load_with_kind(other_tenant, "stolen")
            .await
            .is_err(),
        "AAD bound to tenant_id must reject a transplanted ciphertext"
    );

    sqlx::query(
        "UPDATE vault.tenant_secrets SET meta_kind = 'mystery' WHERE tenant_id = $1 AND key_name = 'stolen'",
    )
    .bind(other_tenant)
    .execute(&mut *lane.pool.acquire().await.expect("db conn"))
    .await
    .expect("corrupt meta_kind");
    assert!(
        lane.vault
            .tenant_load_with_kind(other_tenant, "stolen")
            .await
            .expect("unplaceable returns None")
            .is_none()
    );
    assert!(
        lane.vault
            .tenant_load_many_with_kind(other_tenant, &["stolen".to_owned()])
            .await
            .expect("unplaceable skipped in batch")
            .is_empty()
    );
    let mut conn = lane.pool.acquire().await.expect("db conn");
    let mut tx = conn.begin().await.expect("begin tx");
    assert_eq!(
        lane.vault
            .tenant_open_shared_on(&mut tx, other_tenant, &["stolen".to_owned()])
            .await
            .expect("unplaceable skipped in shared")
            .len(),
        0
    );
    tx.commit().await.expect("commit tx");
    drop(conn);
    let unplaceable = lane
        .vault
        .tenant_rewrite::<&str>(other_tenant, "stolen", |_| Ok(None))
        .await
        .expect_err("unplaceable rewrite refused");
    assert_eq!(unplaceable.code(), error_code::VAULT_DATA_INVALID);

    assert!(
        lane.vault
            .tenant_delete(&lane.tenant, KEY)
            .await
            .expect("delete A")
    );
    assert!(
        !lane
            .vault
            .tenant_delete(&lane.tenant, KEY)
            .await
            .expect("repeat delete A")
    );
    assert!(
        lane.vault
            .tenant_load_with_kind(other_tenant, KEY)
            .await
            .expect("B still present")
            .is_some()
    );
}
