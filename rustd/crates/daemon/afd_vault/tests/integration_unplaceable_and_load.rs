//! Integration coverage for `Unplaceable` fail-closed paths across load,
//! batch-load, shared-open, rewrite, replace, debug trace logging, and
//! foreign-key refusal on conditional host replacement deletes.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::convert::Infallible;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use afd_db::test_util::mint_id;
use afd_vault::Kind;

use crate::support::{Lane, MINTED_AT, body, named};

#[tokio::test(flavor = "multi_thread")]
async fn unplaceable_rows_fail_closed_on_open_rewrite_and_replace_with_debug_traces() {
    af_core::test_util::trace::install_subscriber();
    let _capture = Capture::install();
    let lane = Lane::create().await;

    lane.vault
        .create(
            &lane.workspace,
            &named("good"),
            &body(
                Kind::CustomSecret,
                r#"{"host":"api.acme.test","token":"t1"}"#,
            ),
            MINTED_AT,
        )
        .await
        .expect("create good secret");
    lane.vault
        .replace(
            &lane.workspace,
            &named("good"),
            &body(
                Kind::CustomSecret,
                r#"{"host":"api.acme.test","token":"t2"}"#,
            ),
        )
        .await
        .expect("replace good secret");
    lane.vault
        .replace_locked(&lane.workspace, &named("good"), |stored| {
            assert_eq!(stored, Kind::CustomSecret);
            Ok::<_, Infallible>(body(
                Kind::CustomSecret,
                r#"{"host":"api.acme.test","token":"t3"}"#,
            ))
        })
        .await
        .expect("replace_locked vault ok")
        .expect("infallible");

    let loaded = lane
        .vault
        .load(&lane.workspace, &named("good"))
        .await
        .expect("load good secret")
        .expect("good secret present");
    assert_ne!(loaded.expose(), b"");

    lane.seed_projected_row(
        "unplaceable",
        "good",
        "future_kind",
        None,
        None,
        Some(false),
    )
    .await;

    assert_unplaceable_reads_skipped(&lane).await;
    assert_unplaceable_mutations_refused(&lane).await;

    lane.cleanup().await;
}

async fn assert_unplaceable_reads_skipped(lane: &Lane) {
    let unplaceable_load = lane
        .vault
        .load(&lane.workspace, &named("unplaceable"))
        .await
        .expect("load returns None on unplaceable row");
    assert!(unplaceable_load.is_none());

    let empty_batch = lane
        .vault
        .load_many_with_kind(&lane.workspace, &[])
        .await
        .expect("empty load_many_with_kind");
    assert!(empty_batch.is_empty());

    let batch = lane
        .vault
        .load_many_with_kind(&lane.workspace, &[named("good"), named("unplaceable")])
        .await
        .expect("load_many skips unplaceable rows");
    assert!(batch.contains_key("good"));
    assert!(!batch.contains_key("unplaceable"));

    let mut conn = lane.pool.acquire().await.expect("pooled conn");
    let empty_on = lane
        .vault
        .load_many_on_with_kind(&mut conn, &lane.workspace, &[])
        .await
        .expect("empty load_many_on_with_kind");
    assert!(empty_on.is_empty());
    let shared = lane
        .vault
        .open_shared_on(
            &mut conn,
            &lane.workspace,
            &["good".to_owned(), "unplaceable".to_owned()],
        )
        .await
        .expect("open_shared_on skips unplaceable rows");
    assert_eq!(shared.len(), 1);
    assert_eq!(shared.first().map(|g| g.name.as_str()), Some("good"));
}

async fn assert_unplaceable_mutations_refused(lane: &Lane) {
    let rewrite_err = lane
        .vault
        .rewrite(&lane.workspace, &named("unplaceable"), |_| {
            Ok::<_, Infallible>(None)
        })
        .await
        .expect_err("rewrite must fail closed on unplaceable row");
    assert_eq!(rewrite_err.code(), error_code::VAULT_DATA_INVALID);

    let replace_locked_unplaceable = lane
        .vault
        .replace_locked(&lane.workspace, &named("unplaceable"), |_| {
            Ok::<_, Infallible>(body(Kind::CustomSecret, r#"{"token":"x"}"#))
        })
        .await
        .expect_err("replace_locked must refuse unplaceable row");
    assert_eq!(
        replace_locked_unplaceable.code(),
        error_code::VAULT_DATA_INVALID
    );

    let replace_locked_mismatch = lane
        .vault
        .replace_locked(&lane.workspace, &named("good"), |_| {
            Ok::<_, Infallible>(body(
                Kind::ProviderKey,
                r#"{"provider":"anthropic","api_key":"sk"}"#,
            ))
        })
        .await
        .expect_err("replace_locked must refuse mismatched body kind");
    assert!(replace_locked_mismatch.is_kind_mismatch());

    let replace_unplaceable = lane
        .vault
        .replace(
            &lane.workspace,
            &named("unplaceable"),
            &body(Kind::CustomSecret, r#"{"token":"x"}"#),
        )
        .await
        .expect_err("replace must refuse unplaceable row");
    assert_eq!(replace_unplaceable.code(), error_code::VAULT_DATA_INVALID);
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_replacing_in_maps_model_foreign_key_to_still_referenced() {
    let lane = Lane::create().await;
    lane.store(
        "held-sign-in",
        Kind::CustomSecret,
        r#"{"host":"api.ref.test","token":"tok"}"#,
    )
    .await;

    let mut conn = lane.pool.acquire().await.expect("conn");
    let secret_id: Uuid7 = sqlx::query_scalar(
        "SELECT id FROM vault.secrets WHERE workspace_id = $1 AND key_name = $2",
    )
    .bind(&lane.workspace)
    .bind("held-sign-in")
    .fetch_one(&mut *conn)
    .await
    .expect("secret id");
    let tenant_id: Uuid7 =
        sqlx::query_scalar("SELECT tenant_id FROM identity.workspaces WHERE id = $1")
            .bind(&lane.workspace)
            .fetch_one(&mut *conn)
            .await
            .expect("tenant id");
    sqlx::query(
        "INSERT INTO model.tenant_models \
           (id, tenant_id, model_name, secret_id, workspace_id, selected, created_at, updated_at) \
         VALUES ($1, $2, 'claude-opus-5', $3, $4, true, now(), now())",
    )
    .bind(mint_id())
    .bind(&tenant_id)
    .bind(&secret_id)
    .bind(&lane.workspace)
    .execute(&mut *conn)
    .await
    .expect("model entry referencing secret");
    drop(conn);

    let mut tx_conn = lane.pool.acquire().await.expect("conn for tx");
    let mut tx = sqlx::Connection::begin(&mut *tx_conn)
        .await
        .expect("begin tx");
    let err = lane
        .keyless_directory()
        .delete_replacing_in(
            &mut tx,
            &lane.workspace,
            &named("held-sign-in"),
            Kind::CustomSecret,
            "api.ref.test",
        )
        .await
        .expect_err("FK violation must map to StillReferenced");
    assert!(err.is_still_referenced());
    tx.rollback().await.expect("rollback tx");

    lane.cleanup().await;
}
