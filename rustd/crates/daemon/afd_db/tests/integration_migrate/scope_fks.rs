//! `M265_002` Dimension 4.3 (`S12` + `NEW-1`): composite `(fleet_id, workspace_id)`
//! foreign keys prove scope integrity on `fleet.triggers` and `memory.entries` and
//! cascade workspace deletions through indexed `fleet_id` paths without scanning
//! `memory.entries` by unindexed `workspace_id`.

use super::*;
use afd_db::constraint::violates_foreign_key;
use afd_db::test_util::{FleetSeed, TenantSeed, WorkspaceSeed, mint_id};
use sqlx::Connection as _;

async fn seed_two_workspaces(
    connection: &mut PgConnection,
) -> (af_core::id::Uuid7, af_core::id::Uuid7, af_core::id::Uuid7) {
    let tenant = mint_id();
    let ws_a = mint_id();
    let ws_b = mint_id();
    let fleet_a = mint_id();
    TenantSeed::new(&tenant)
        .insert(&mut *connection)
        .await
        .unwrap();
    WorkspaceSeed::new(&ws_a, &tenant)
        .insert(&mut *connection)
        .await
        .unwrap();
    WorkspaceSeed::new(&ws_b, &tenant)
        .insert(&mut *connection)
        .await
        .unwrap();
    FleetSeed::new(&fleet_a, &ws_a, &tenant, "active")
        .insert(&mut *connection)
        .await
        .unwrap();
    (ws_a, ws_b, fleet_a)
}

async fn assert_cross_workspace_inserts_refused(
    connection: &mut PgConnection,
    fleet_a: &af_core::id::Uuid7,
    ws_b: &af_core::id::Uuid7,
) {
    let bad_trigger = sqlx::query(
        "INSERT INTO fleet.triggers (id, fleet_id, workspace_id, trigger_type, source, created_at) \
         VALUES ($1, $2, $3, 'webhook', 'github', now())",
    )
    .bind(mint_id())
    .bind(fleet_a)
    .bind(ws_b)
    .execute(&mut *connection)
    .await
    .expect_err("cross-workspace trigger must violate fk_triggers_fleet_workspace");
    assert!(violates_foreign_key(
        &bad_trigger,
        "fk_triggers_fleet_workspace"
    ));

    let bad_memory = sqlx::query(
        "INSERT INTO memory.entries (id, fleet_id, workspace_id, key, content, category, workspace_visible, created_at, updated_at) \
         VALUES ($1, $2, $3, 'k', 'v', 'fact', false, now(), now())",
    )
    .bind(mint_id())
    .bind(fleet_a)
    .bind(ws_b)
    .execute(&mut *connection)
    .await
    .expect_err("cross-workspace memory entry must violate fk_entries_fleet_workspace");
    assert!(violates_foreign_key(
        &bad_memory,
        "fk_entries_fleet_workspace"
    ));

    let bad_upload = sqlx::query(
        "INSERT INTO fleet.uploads (id, workspace_id, fleet_id, name, media_type, size_bytes, sha256, bucket_reference, stored_at, created_at, updated_at) \
         VALUES ($1, $2, $3, 'q3.pdf', 'application/pdf', 12, '00', 'bucket', now(), now(), now())",
    )
    .bind(mint_id())
    .bind(ws_b)
    .bind(fleet_a)
    .execute(&mut *connection)
    .await
    .expect_err("cross-workspace upload must violate fk_uploads_fleet_workspace");
    assert!(violates_foreign_key(
        &bad_upload,
        "fk_uploads_fleet_workspace"
    ));
}

async fn assert_cascade_uses_indexes(
    connection: &mut PgConnection,
    ws_a: &af_core::id::Uuid7,
    fleet_a: &af_core::id::Uuid7,
) {
    let mut tx = connection.begin().await.unwrap();
    sqlx::query("SET LOCAL enable_seqscan = off")
        .execute(&mut *tx)
        .await
        .unwrap();
    let memory_plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS) SELECT id FROM memory.entries \
         WHERE fleet_id = $1 AND workspace_id = $2",
    )
    .bind(fleet_a)
    .bind(ws_a)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    let trigger_plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS) SELECT id FROM fleet.triggers \
         WHERE fleet_id = $1 AND workspace_id = $2",
    )
    .bind(fleet_a)
    .bind(ws_a)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    let upload_plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS) SELECT id FROM fleet.uploads \
         WHERE fleet_id = $1 AND workspace_id = $2",
    )
    .bind(fleet_a)
    .bind(ws_a)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    let memory_text = memory_plan.join("\n");
    assert!(
        memory_text.contains("Index"),
        "memory.entries cascade path must use an index:\n{memory_text}"
    );
    let trigger_text = trigger_plan.join("\n");
    assert!(
        trigger_text.contains("Index"),
        "fleet.triggers cascade path must use an index:\n{trigger_text}"
    );
    let upload_text = upload_plan.join("\n");
    assert!(
        upload_text.contains("Index"),
        "fleet.uploads cascade path must use an index:\n{upload_text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_scope_fks_enforce_workspace_match_and_cascade_through_indexes() {
    let (database, db) = migrated().await;
    let mut connection = db.acquire().await.unwrap();
    let (ws_a, ws_b, fleet_a) = seed_two_workspaces(&mut connection).await;

    assert_cross_workspace_inserts_refused(&mut connection, &fleet_a, &ws_b).await;

    sqlx::query(
        "INSERT INTO fleet.triggers (id, fleet_id, workspace_id, trigger_type, source, created_at) \
         VALUES ($1, $2, $3, 'webhook', 'github', now())",
    )
    .bind(mint_id())
    .bind(&fleet_a)
    .bind(&ws_a)
    .execute(&mut *connection)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO memory.entries (id, fleet_id, workspace_id, key, content, category, workspace_visible, created_at, updated_at) \
         VALUES ($1, $2, $3, 'k', 'v', 'fact', false, now(), now())",
    )
    .bind(mint_id())
    .bind(&fleet_a)
    .bind(&ws_a)
    .execute(&mut *connection)
    .await
    .unwrap();

    let upload_id = mint_id();
    sqlx::query(
        "INSERT INTO fleet.uploads (id, workspace_id, fleet_id, name, media_type, size_bytes, sha256, bucket_reference, stored_at, created_at, updated_at) \
         VALUES ($1, $2, $3, 'q3.pdf', 'application/pdf', 12, '00', 'bucket-ref', now(), now(), now())",
    )
    .bind(&upload_id)
    .bind(&ws_a)
    .bind(&fleet_a)
    .execute(&mut *connection)
    .await
    .unwrap();

    assert_cascade_uses_indexes(&mut connection, &ws_a, &fleet_a).await;

    sqlx::query("DELETE FROM identity.workspaces WHERE id = $1")
        .bind(&ws_a)
        .execute(&mut *connection)
        .await
        .unwrap();
    let remaining: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM fleet.triggers WHERE fleet_id = $1), \
                (SELECT count(*) FROM memory.entries WHERE fleet_id = $1), \
                (SELECT count(*) FROM fleet.uploads WHERE fleet_id = $1), \
                (SELECT count(*) FROM runner.checkpoint_purges WHERE checkpoint_object_id = $2)",
    )
    .bind(&fleet_a)
    .bind(&upload_id)
    .fetch_one(&mut *connection)
    .await
    .unwrap();
    assert_eq!(
        remaining,
        (0, 0, 0, 1),
        "workspace delete cascades all three children and queues upload purge"
    );

    drop(connection);
    db.close().await;
    database.cleanup().await;
}
