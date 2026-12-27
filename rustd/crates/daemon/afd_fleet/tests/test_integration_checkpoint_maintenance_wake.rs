//! `checkpoint_maintenance` opens zero vault sessions when idle, reports
//! `next_checkpoint_maintenance_delay() == None` on empty tables, and wakes
//! immediately on checkpoint mutations or orphan purge rows.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_bus::Subject;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database, transactions_begun};
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::durable_task::{
    CheckpointMaintenanceCursor, DurableTaskDependencies, DurableTaskLifecycle as _, DurableTasks,
    storage::{CheckpointKeys, CheckpointStorageConfig, R2CheckpointStore},
};
use afd_fleet::run::Runs;
use afd_turns::Turns;
use afd_vault::Vault;

async fn seed_pending_purge(owner: &afd_db::Db) {
    let (tenant, workspace, object_id) = (mint_id(), mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *conn)
        .await
        .expect("seed workspace");
    sqlx::query(
        "INSERT INTO runner.checkpoint_purges \
         (checkpoint_object_id, workspace_id, bucket_reference, next_attempt_at, created_at, updated_at) \
         VALUES ($1, $2, 'idle-bucket', statement_timestamp() + interval '10 seconds', now(), now())",
    )
    .bind(&object_id)
    .bind(&workspace)
    .execute(&mut *conn)
    .await
    .expect("seed pending purge");
}

fn build_tasks_with_missing_bag(db: &afd_db::Db, bus: &afd_bus::Handle) -> DurableTasks {
    // Storage config points to an absent admin workspace vault bag: if `purge::run`
    // eagerly opened `storage.session()` while idle, `maintain_checkpoints` would fail.
    let kek = Arc::new(Kek::from_bytes([0x55; 32]));
    let vault = Vault::new(db.clone(), Arc::clone(&kek), Entropy::new());
    let keys = CheckpointKeys::new(
        db.clone(),
        vault,
        af_wire::durable_task::CheckpointCipher::default(),
    )
    .with_bus(bus.clone());
    let config = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: "https://example.invalid".to_owned(),
        bucket: "idle-bucket".to_owned(),
        credential_name: "missing-admin-bag".to_owned(),
    })
    .validate()
    .expect("valid storage config");
    let client = afd_identity::direct::direct(Duration::from_secs(1))
        .build()
        .expect("http client");
    let storage = R2CheckpointStore::new(config, mint_id(), keys, client);
    DurableTasks::new(
        Runs::new(db.clone(), bus.clone(), Entropy::new()),
        Turns::new(db.clone(), bus.clone(), Entropy::new()),
        DurableTaskDependencies {
            admin_workspace: None,
            biller: Arc::new(afd_billing::ledger::LedgerBiller::new(db.clone())),
            providers: afd_credential::provider::Providers::new(db.clone(), kek, Entropy::new()),
            github: None,
            storage: Some(storage),
        },
    )
}

async fn assert_idle_and_orphan_wake(
    tasks: &DurableTasks,
    owner: &afd_db::Db,
    bus: &afd_bus::Handle,
    wake_sub: &mut afd_bus::Subscription,
) {
    let mut cursor = CheckpointMaintenanceCursor::default();
    let pass = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("idle maintenance pass must skip vault session");
    assert_eq!(
        (pass.owners, pass.bases, pass.objects, pass.purged),
        (0, 0, 0, 0)
    );
    assert_eq!(
        tasks
            .next_checkpoint_maintenance_delay()
            .await
            .expect("idle delay"),
        None
    );

    seed_pending_purge(owner).await;
    let next_due = tasks
        .next_checkpoint_maintenance_delay()
        .await
        .expect("next_due with pending purge")
        .expect("pending purge must produce exact deadline");
    assert!(
        next_due > Duration::from_secs(1) && next_due <= Duration::from_secs(12),
        "{next_due:?}"
    );

    bus.publish(&Subject::CheckpointMaintenanceWake, "")
        .await
        .expect("publish wake");
    let received = tokio::time::timeout(Duration::from_secs(1), wake_sub.recv())
        .await
        .expect("wake received promptly")
        .expect("bus alive");
    assert!(matches!(received, afd_bus::Received::Message(_)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_checkpoint_maintenance_wakes_on_orphan_and_skips_when_idle() {
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");
    let db = lane.open(DbRole::Api, &[]).await;
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let mut wake_sub = bus
        .subscribe(&Subject::CheckpointMaintenanceWake)
        .await
        .expect("subscribe checkpoint maintenance wake");
    let tasks = build_tasks_with_missing_bag(&db, &bus);
    assert_idle_and_orphan_wake(&tasks, &owner, &bus, &mut wake_sub).await;
    db.close().await;
    owner.close().await;
    lane.cleanup().await;
}

async fn seed_bases(owner: &afd_db::Db, workspace: &Uuid7, aged: usize, fresh: usize) {
    let mut conn = owner.acquire().await.expect("owner conn");
    let digest = "a".repeat(64);
    let commit = "b".repeat(40);
    for idx in 0..(aged + fresh) {
        let base_id = mint_id();
        let page_id = mint_id();
        let age_secs: f64 = if idx < aged { 7200.0 } else { 0.0 };
        sqlx::query(
            "INSERT INTO runner.checkpoint_bases \
             (id, workspace_id, repository, commit_oid, format_version, toolbox_digest, \
              page_ids, manifest_root, logical_bytes, entry_count, ready_at, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, 1, $5, ARRAY[$6::uuid], $5, 1024, 1, \
                     now() - make_interval(secs => $7), now() - make_interval(secs => $7), \
                     now() - make_interval(secs => $7))",
        )
        .bind(&base_id)
        .bind(workspace)
        .bind(format!("github:repo-{idx}"))
        .bind(&commit)
        .bind(&digest)
        .bind(&page_id)
        .bind(age_secs)
        .execute(&mut *conn)
        .await
        .expect("seed checkpoint base");
    }
}

async fn seed_two_workspaces_with_bases(owner: &afd_db::Db) -> (Uuid7, Uuid7) {
    let (tenant, ws_a, ws_b) = (mint_id(), mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(&ws_a, &tenant)
        .insert(&mut *conn)
        .await
        .expect("seed ws_a");
    WorkspaceSeed::new(&ws_b, &tenant)
        .insert(&mut *conn)
        .await
        .expect("seed ws_b");
    drop(conn);
    seed_bases(owner, &ws_a, 10, 1).await;
    seed_bases(owner, &ws_b, 3, 0).await;
    (ws_a, ws_b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_checkpoint_maintenance_groups_bases_and_folds_workspace_lock() {
    let (lane, owner) = counted_database().await;
    let db = lane.open(DbRole::Api, &[]).await;
    let namespace = format!("ckpt-bases-{}", mint_id());
    let bus = afd_bus::test_util::lane_in(&namespace)
        .await
        .expect("isolated lane bus");
    let tasks = build_tasks_with_missing_bag(&db, &bus);
    let (_ws_a, _ws_b) = seed_two_workspaces_with_bases(&owner).await;

    let mut cursor = CheckpointMaintenanceCursor::default();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let pass = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("grouped base retention pass");
    let ran = window.close().await;
    let tx_delta = transactions_begun(&owner).await - tx_before;

    let lock_calls = ran.calls_containing("lock_workspace");
    let delete_calls = ran.calls_containing("DELETE FROM runner.checkpoint_bases");
    let total_sql = ran.total();

    assert_eq!(pass.bases, 13, "all 13 aged bases across 2 workspaces");
    let mut conn = owner.acquire().await.expect("owner verify conn");
    let surviving: i64 = sqlx::query_scalar("SELECT count(*) FROM runner.checkpoint_bases")
        .fetch_one(&mut *conn)
        .await
        .expect("count surviving bases");
    drop(conn);
    assert_eq!(surviving, 1, "fresh base in ws_a must survive");
    assert_eq!(
        (tx_delta, lock_calls, delete_calls, total_sql),
        (2, 2, 2, 10),
        "2 workspaces must take 2 txns, 2 folded locks, 2 deletes, 10 total SQL; saw statements: {:?}",
        ran.statements()
    );
    let follow_up = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("idle follow-up pass");
    assert_eq!(follow_up.bases, 0);

    db.close().await;
    owner.close().await;
    lane.cleanup().await;
}
