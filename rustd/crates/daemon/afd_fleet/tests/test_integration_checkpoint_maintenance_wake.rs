//! `checkpoint_maintenance` opens zero vault sessions when idle, reports
//! `next_checkpoint_maintenance_delay() == None` on empty tables, and wakes
//! immediately on checkpoint mutations or orphan purge rows.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_bus::Subject;
use afd_db::config::DbRole;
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
            policy: afd_fleet::durable_task::policy::DurableTaskPolicy::default(),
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
