//! Reader-writer checkpoint advisory locks: concurrent commits across distinct
//! lanes in one workspace run in parallel while workspace key rotation and
//! orphan garbage collection strictly serialize behind active lane commits.
#![cfg(feature = "test-util")]
#![expect(clippy::expect_used, reason = "integration preconditions fail loudly")]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::secret::Kek;
use af_wire::durable_task::CheckpointCipher;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::durable_task::storage::CheckpointKeys;
use sqlx::Connection as _;

use crate::report_seed::FIXTURE_KEK_HEX;

const BLOCK_PROBE: Duration = Duration::from_millis(120);
const UNBLOCK_TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_rw_advisory_locks_parallel_lanes_vs_key_rotation_and_gc() {
    let db = TestDatabase::shared()
        .open(DbRole::Api, &[("DATABASE_POOL_SIZE_API", "16")])
        .await;
    let (tenant, workspace, fleet_a, fleet_b) = (mint_id(), mint_id(), mint_id(), mint_id());
    seed_two_fleets(&db, &tenant, &workspace, &fleet_a, &fleet_b).await;

    let keys = CheckpointKeys::over(
        db.clone(),
        Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("fixture kek")),
        CheckpointCipher::Aes256Gcm,
    );
    let _initial_key = keys
        .save_key(&workspace)
        .await
        .expect("seed checkpoint key");

    // Hold Fleet A's shared workspace + exclusive lane lock open.
    let mut conn_a = db.acquire().await.expect("conn_a");
    let mut tx_a = conn_a.begin().await.expect("tx_a");
    lock_lane(&mut tx_a, &workspace, fleet_a.as_str()).await;

    // Fleet B commits concurrently in the same workspace with zero blocking.
    commit_parallel_lane(&db, &workspace, fleet_b.as_str()).await;

    // Exclusive workspace writers (key rotation + orphan GC) must wait behind Fleet A.
    let (mut rotate_task, mut gc_task) = spawn_exclusive_writers(&db, &keys, &workspace);
    assert_blocked(&mut rotate_task, "workspace key rotation").await;
    assert_blocked(&mut gc_task, "workspace orphan GC").await;

    // Releasing Fleet A unblocks both exclusive writers cleanly.
    tx_a.commit().await.expect("Fleet A commits");
    drop(conn_a);

    let rotated = tokio::time::timeout(UNBLOCK_TIMEOUT, rotate_task)
        .await
        .expect("rotation unblocks promptly")
        .expect("rotation task succeeds");
    assert!(rotated, "workspace existed and key rotated");
    tokio::time::timeout(UNBLOCK_TIMEOUT, gc_task)
        .await
        .expect("orphan GC unblocks promptly")
        .expect("orphan GC task succeeds");

    db.close().await;
}

async fn commit_parallel_lane(db: &afd_db::Db, workspace: &Uuid7, scope_key: &str) {
    let mut conn = db.acquire().await.expect("parallel lane conn");
    let mut tx = conn.begin().await.expect("parallel lane tx");
    tokio::time::timeout(UNBLOCK_TIMEOUT, lock_lane(&mut tx, workspace, scope_key))
        .await
        .expect("parallel lane must not block behind shared workspace lock");
    tx.commit()
        .await
        .expect("parallel lane commits concurrently");
}

fn spawn_exclusive_writers(
    db: &afd_db::Db,
    keys: &CheckpointKeys,
    workspace: &Uuid7,
) -> (tokio::task::JoinHandle<bool>, tokio::task::JoinHandle<()>) {
    let rotate_keys = keys.clone();
    let rotate_ws = workspace.clone();
    let rotate = tokio::spawn(async move {
        rotate_keys
            .rotate(&rotate_ws)
            .await
            .expect("rotation commits cleanly")
            .is_some()
    });

    let gc_db = db.clone();
    let gc_ws = workspace.clone();
    let gc = tokio::spawn(async move {
        let mut conn = gc_db.acquire().await.expect("gc conn");
        let mut tx = conn.begin().await.expect("gc tx");
        sqlx::query_scalar::<_, Uuid7>("SELECT id FROM identity.lock_workspace_storage($1)")
            .bind(&gc_ws)
            .fetch_one(&mut *tx)
            .await
            .expect("exclusive workspace GC lock");
        tx.commit().await.expect("gc tx commit");
    });
    (rotate, gc)
}

async fn assert_blocked<T>(task: &mut tokio::task::JoinHandle<T>, label: &str) {
    assert!(
        tokio::time::timeout(BLOCK_PROBE, task).await.is_err(),
        "{label} must wait until active shared lane commit finishes"
    );
}

async fn seed_two_fleets(
    db: &afd_db::Db,
    tenant: &Uuid7,
    workspace: &Uuid7,
    fleet_a: &Uuid7,
    fleet_b: &Uuid7,
) {
    let mut conn = db.acquire().await.expect("seed conn");
    TenantSeed::new(tenant)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(workspace, tenant)
        .insert(&mut *conn)
        .await
        .expect("seed workspace");
    FleetSeed::new(fleet_a, workspace, tenant, "active")
        .name("lane-a")
        .insert(&mut *conn)
        .await
        .expect("seed fleet A");
    FleetSeed::new(fleet_b, workspace, tenant, "active")
        .name("lane-b")
        .insert(&mut *conn)
        .await
        .expect("seed fleet B");
}

async fn lock_lane(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace: &Uuid7,
    scope_key: &str,
) {
    let locked: Uuid7 = sqlx::query_scalar("SELECT id FROM identity.lock_thread_storage($1, $2)")
        .bind(workspace)
        .bind(scope_key)
        .fetch_one(&mut **tx)
        .await
        .expect("acquire shared workspace + exclusive lane lock");
    assert_eq!(locked, *workspace);
}
