//! Durable-task lifecycle control and batch S3 `DeleteObjects` garbage
//! collection helpers for the packed CAS end-to-end suite.
#![expect(
    clippy::expect_used,
    reason = "test assertions: GC and task control failures must fail loudly"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_wire::durable_task::CheckpointCipher;
use afd_fleet::durable_task::policy::DurableTaskPolicy;
use afd_fleet::durable_task::storage::{CheckpointKeys, R2CheckpointStore};
use afd_fleet::durable_task::{
    CheckpointMaintenanceCursor, DurableTaskControl, DurableTaskDependencies,
    DurableTaskLifecycle as _, DurableTaskScope, DurableTasks,
};

use super::s3_server::{BUCKET, S3Server};
use crate::e2e::Scenario;

/// Applies `control` (`Resume` or `Cancel`) to `task` through `DurableTasks`
/// with its current strong `ETag` and generation, then wakes the fleet.
pub(super) async fn control_task(
    scene: &Scenario,
    task: &Uuid7,
    admin: &Uuid7,
    s3: &S3Server,
    control: DurableTaskControl,
) {
    let tasks = maintenance_plane(scene, admin, s3);
    let scope = DurableTaskScope {
        fleet_id: scene.fleet.clone(),
        workspace_id: scene.workspace.clone(),
    };
    let snap = tasks.read(&scope, task).await.expect("read durable task");
    let tag = snap.etag();
    tasks
        .control(&scope, task, &tag, snap.context.generation, control)
        .await
        .expect("apply durable task control");
    if control == DurableTaskControl::Resume {
        afd_bus::wake::publish(&scene.booted.bus, scene.fleet.clone()).await;
    }
}

/// Backdates retention/orphan/reclaim clocks for this cancelled task's workspace
/// and drives `DurableTasks::maintain_checkpoints` until every object is purged
/// through batch S3 `DeleteObjects`.
pub(super) async fn run_batch_gc(scene: &Scenario, task: &Uuid7, admin: &Uuid7, s3: &S3Server) {
    expire_workspace_checkpoints(scene, task).await;
    let tasks = maintenance_plane(scene, admin, s3);
    let mut cursor = CheckpointMaintenanceCursor::default();
    let (mut total_owners, mut total_purged) = (0_u64, 0_u64);
    for _pass in 0..16 {
        let step = tasks
            .maintain_checkpoints(&mut cursor)
            .await
            .expect("checkpoint maintenance pass");
        total_owners += step.owners;
        total_purged += step.purged;
        if (
            step.owners,
            step.bases,
            step.objects,
            step.purged,
            step.deferred,
        ) == (0, 0, 0, 0, 0)
        {
            break;
        }
    }
    assert!(
        total_owners >= 1,
        "retention deleted cancelled task generations"
    );
    assert!(
        total_purged >= 1,
        "batch GC purged retired S3 checkpoint objects"
    );
    assert!(
        s3.delete_batches() >= 1,
        "GC issued S3 batch POST /?delete requests"
    );
    let ws_prefix = format!("/{BUCKET}/workspaces/{}/objects/", scene.workspace.as_str());
    let remaining_s3: Vec<String> = s3
        .snapshot_objects()
        .into_keys()
        .filter(|key| key.starts_with(&ws_prefix))
        .collect();
    assert!(
        remaining_s3.is_empty(),
        "all workspace objects removed from S3, left: {remaining_s3:?}"
    );
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let purges_left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM runner.checkpoint_purges WHERE workspace_id = $1")
            .bind(&scene.workspace)
            .fetch_one(&mut *conn)
            .await
            .expect("count remaining purges");
    assert_eq!(purges_left, 0, "all checkpoint_purges rows cleared");
}

async fn expire_workspace_checkpoints(scene: &Scenario, task: &Uuid7) {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE fleet.durable_tasks \
            SET terminal_at = now() - interval '30 days', \
                checkpoint_cleanup_at = now() - interval '1 minute' \
          WHERE id = $1",
    )
    .bind(task)
    .execute(&mut *conn)
    .await
    .expect("backdate task retention");
    sqlx::query(
        "UPDATE runner.checkpoint_bases \
            SET updated_at = now() - interval '30 days' \
          WHERE workspace_id = $1",
    )
    .bind(&scene.workspace)
    .execute(&mut *conn)
    .await
    .expect("backdate base retention");
    sqlx::query(
        "UPDATE runner.checkpoint_objects \
            SET updated_at = now() - interval '30 days', \
                reclaim_after_at = now() - interval '1 minute' \
          WHERE workspace_id = $1",
    )
    .bind(&scene.workspace)
    .execute(&mut *conn)
    .await
    .expect("backdate object reclaim");
}

fn maintenance_plane(scene: &Scenario, admin: &Uuid7, s3: &S3Server) -> DurableTasks {
    let entropy = Entropy::new();
    let db = scene.booted.database.clone();
    let kek = Arc::new(Kek::from_hex(crate::e2e::GOOD_KEK).expect("GOOD_KEK"));
    let runs = afd_fleet::run::Runs::new(db.clone(), scene.booted.bus.clone(), entropy.clone());
    let turns = afd_turns::Turns::new(db.clone(), scene.booted.bus.clone(), entropy.clone());
    let providers = afd_credential::provider::Providers::new(db.clone(), Arc::clone(&kek), entropy);
    let biller = agentsfleetd::billing::biller(db.clone(), afd_billing::TrancheConfig::default());
    let config = garde::Unvalidated::new(S3Server::storage_config())
        .validate()
        .expect("valid S3 storage config");
    let keys = CheckpointKeys::over(db, kek, CheckpointCipher::Aes256Gcm);
    let store = R2CheckpointStore::new(config, admin.clone(), keys, s3.client());
    DurableTasks::new(
        runs,
        turns,
        DurableTaskDependencies {
            policy: DurableTaskPolicy::default(),
            admin_workspace: Some(admin.clone()),
            biller,
            providers,
            github: None,
            storage: Some(store),
        },
    )
}
