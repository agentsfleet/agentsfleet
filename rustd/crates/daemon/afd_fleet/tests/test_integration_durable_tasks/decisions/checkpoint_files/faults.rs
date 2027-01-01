//! Refusal, storage outage, tombstone, rotated-key, format-version, and
//! deterministic concurrent-read contention checks.
#![expect(
    clippy::expect_used,
    reason = "integration tests assert checkpoint file refusals loudly"
)]

use std::sync::Arc;

use af_core::{error_code, id::Uuid7};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{
    CheckpointFileCaller, DurableTaskLifecycle as _, DurableTaskRun, DurableTaskScope, DurableTasks,
};
use afd_vault::{CHECKPOINT_KEY_NAME, Kind, SecretBody, SecretName};
use futures_util::TryStreamExt as _;
use serde_json::value::RawValue;
use tokio::sync::Barrier;

use super::super::{
    super::fixture::{Case, id},
    checkpoint_remote::configured,
    checkpoint_server::Server,
    fixture::Decisions,
};
use super::chain::{SeededChain, seed_single_file_checkpoint};
use super::upload::read_all;

const FOREIGN_KEY: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

pub(super) async fn verify_refusals(case: &Case, tasks: &DurableTasks, task_id: &Uuid7) {
    verify_range_and_path_refusals(case, tasks, task_id).await;
    verify_scope_and_fence_refusals(case, tasks, task_id).await;
}

async fn verify_range_and_path_refusals(case: &Case, tasks: &DurableTasks, task_id: &Uuid7) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let bad_order = tasks
        .open_checkpoint_file(scope, task_id, "base.txt")
        .await
        .expect("open for bad range");
    assert_eq!(
        bad_order.stream(5, 3).await.err().expect("reversed").code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
    let past_end = tasks
        .open_checkpoint_file(scope, task_id, "base.txt")
        .await
        .expect("open for past-end range");
    assert_eq!(
        past_end.stream(0, 13).await.err().expect("past end").code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
    for not_a_file in ["out", "out/latest", "removed.txt", "missing.txt"] {
        assert_eq!(
            tasks
                .open_checkpoint_file(scope, task_id, not_a_file)
                .await
                .expect_err(not_a_file)
                .code(),
            error_code::DURABLE_TASK_NOT_FOUND
        );
    }
}

async fn verify_scope_and_fence_refusals(case: &Case, tasks: &DurableTasks, task_id: &Uuid7) {
    let other_scope = DurableTaskScope {
        workspace_id: case.scope.workspace_id.clone(),
        fleet_id: mint_id(),
    };
    assert_eq!(
        tasks
            .list_checkpoint_files(CheckpointFileCaller::Scope(&other_scope), task_id, None, 10)
            .await
            .expect_err("wrong fleet")
            .code(),
        error_code::DURABLE_TASK_NOT_FOUND
    );
    let stale_run = DurableTaskRun {
        fencing_token: case.run().fencing_token + 1,
        ..case.run()
    };
    assert_eq!(
        tasks
            .list_checkpoint_files(CheckpointFileCaller::Run(stale_run), task_id, None, 10)
            .await
            .expect_err("stale fence")
            .code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );
    let foreign = mint_id();
    let foreign_run = DurableTaskRun {
        runner_id: &foreign,
        ..case.run()
    };
    assert_eq!(
        tasks
            .open_checkpoint_file(CheckpointFileCaller::Run(foreign_run), task_id, "base.txt")
            .await
            .expect_err("foreign runner")
            .code(),
        error_code::RUN_NOT_FOUND
    );
}

pub(super) async fn verify_storage_faults(
    case: &Case,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    server: &Server,
    seeded: &SeededChain,
) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let (k1, b1) = remove_object(server, &seeded.chunk_ids[0]);
    let missing_head = tasks
        .open_checkpoint_file(scope, task_id, "chunked.bin")
        .await
        .expect("open before missing head");
    assert_eq!(
        missing_head
            .stream(0, 36)
            .await
            .err()
            .expect("chunk 1")
            .code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
    restore_object(server, k1, b1);

    let (k2, b2) = remove_object(server, &seeded.chunk_ids[1]);
    let mid_fail = tasks
        .open_checkpoint_file(scope, task_id, "chunked.bin")
        .await
        .expect("open before mid-stream failure");
    let mut stream = mid_fail.stream(0, 36).await.expect("chunk 1 ok");
    assert_eq!(
        stream.try_next().await.expect("chunk 1 bytes").as_deref(),
        Some(b"chunk-0001-".as_slice())
    );
    assert_eq!(
        stream.try_next().await.expect_err("chunk 2 fails").code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
    restore_object(server, k2, b2);
}

fn remove_object(server: &Server, suffix: &str) -> (String, Vec<u8>) {
    let mut guard = server.objects.lock().expect("objects lock");
    let key = guard
        .keys()
        .find(|k| k.ends_with(suffix))
        .expect("object key")
        .clone();
    let bytes = guard.remove(&key).expect("remove object");
    (key, bytes)
}

fn restore_object(server: &Server, key: String, bytes: Vec<u8>) {
    server
        .objects
        .lock()
        .expect("objects lock")
        .insert(key, bytes);
}

pub(super) async fn fault_cases(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let task_id = id(&task.durable_task_id);
    let tasks = configured(&fixture, &server).await;

    let (committed, object) =
        seed_single_file_checkpoint(case, &tasks, &task, &server, "report.txt", b"sealed-report")
            .await;
    verify_concurrent_reads(case, &tasks, &task_id).await;
    verify_reclaim_pin_refresh(case, &tasks, &task_id, &object.object_id).await;
    verify_tombstoned_object(case, &tasks, &task_id, &object.object_id).await;
    verify_key_faults(case, &fixture, &tasks, &task_id).await;
    verify_incompatible_format(case, &tasks, &task_id, &committed.checkpoint_id).await;

    fixture.model.finish().await.expect("model cleanup");
    server.finish().await;
}

async fn verify_concurrent_reads(case: &Case, tasks: &DurableTasks, task_id: &Uuid7) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let barrier = Arc::new(Barrier::new(3));
    let (b1, b2, b3) = (
        Arc::clone(&barrier),
        Arc::clone(&barrier),
        Arc::clone(&barrier),
    );
    let list_fut = async {
        b1.wait().await;
        tasks.list_checkpoint_files(scope, task_id, None, 10).await
    };
    let open = async |b: Arc<Barrier>| {
        b.wait().await;
        let reader = tasks
            .open_checkpoint_file(scope, task_id, "report.txt")
            .await?;
        read_all(reader, 0, 13).await
    };
    let (listed, bytes_a, bytes_b) = tokio::join!(list_fut, open(b2), open(b3));
    assert_eq!(listed.expect("concurrent list").total, Some(1));
    assert_eq!(bytes_a.expect("concurrent open a"), b"sealed-report");
    assert_eq!(bytes_b.expect("concurrent open b"), b"sealed-report");
}

async fn verify_reclaim_pin_refresh(
    case: &Case,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    object_id: &str,
) {
    let (scope, obj_id) = (CheckpointFileCaller::Scope(&case.scope), id(object_id));
    let mut conn = case.held.fixtures.database.acquire().await.expect("db");
    let before: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "UPDATE runner.checkpoint_objects SET reclaim_after_at = now() + interval '10 seconds' \
         WHERE id = $1 RETURNING reclaim_after_at",
    )
    .bind(&obj_id)
    .fetch_one(&mut *conn)
    .await
    .expect("shorten reclaim_after_at");
    let barrier = Arc::new(Barrier::new(2));
    let open = async |b: Arc<Barrier>| {
        b.wait().await;
        let reader = tasks
            .open_checkpoint_file(scope, task_id, "report.txt")
            .await?;
        read_all(reader, 0, 13).await
    };
    let (a, b) = tokio::join!(open(Arc::clone(&barrier)), open(Arc::clone(&barrier)));
    assert_eq!(
        (a.expect("refresh a"), b.expect("refresh b")),
        (b"sealed-report".to_vec(), b"sealed-report".to_vec())
    );
    let after: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT reclaim_after_at FROM runner.checkpoint_objects WHERE id = $1")
            .bind(&obj_id)
            .fetch_one(&mut *conn)
            .await
            .expect("read refreshed reclaim_after_at");
    assert!(after.to_jiff() > before.to_jiff(), "pin should extend");
}

async fn verify_tombstoned_object(
    case: &Case,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    object_id: &str,
) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let mut conn = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query("UPDATE runner.checkpoint_objects SET tombstoned_at = now() WHERE id = $1")
        .bind(id(object_id))
        .execute(&mut *conn)
        .await
        .expect("tombstone object");
    assert_eq!(
        tasks
            .open_checkpoint_file(scope, task_id, "report.txt")
            .await
            .expect_err("tombstoned object")
            .code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
    sqlx::query("UPDATE runner.checkpoint_objects SET tombstoned_at = NULL WHERE id = $1")
        .bind(id(object_id))
        .execute(&mut *conn)
        .await
        .expect("restore object");
    let reader = tasks
        .open_checkpoint_file(scope, task_id, "report.txt")
        .await
        .expect("reopen after clearing tombstone");
    assert_eq!(
        read_all(reader, 0, 13).await.expect("restored"),
        b"sealed-report"
    );
}

async fn verify_key_faults(
    case: &Case,
    fixture: &Decisions<'_>,
    tasks: &DurableTasks,
    task_id: &Uuid7,
) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let foreign = RawValue::from_string(format!(r#"{{"key":"{FOREIGN_KEY}"}}"#)).expect("key json");
    fixture
        .vault
        .replace(
            &case.scope.workspace_id,
            &SecretName::parse(CHECKPOINT_KEY_NAME).expect("key name"),
            &SecretBody::parse(&foreign, Kind::EncryptionKey).expect("key body"),
        )
        .await
        .expect("rotate workspace key");
    assert_eq!(
        tasks
            .open_checkpoint_file(scope, task_id, "report.txt")
            .await
            .expect_err("rotated key")
            .code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
    let mut conn = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1 AND key_name = $2")
        .bind(&case.scope.workspace_id)
        .bind(CHECKPOINT_KEY_NAME)
        .execute(&mut *conn)
        .await
        .expect("delete workspace key");
    assert_eq!(
        tasks
            .open_checkpoint_file(scope, task_id, "report.txt")
            .await
            .expect_err("missing key")
            .code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
}

async fn verify_incompatible_format(
    case: &Case,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    checkpoint_id: &str,
) {
    let mut conn = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query(
        "UPDATE runner.checkpoints SET manifest = jsonb_set(manifest, '{format_version}', '99'::jsonb) WHERE id = $1",
    )
    .bind(id(checkpoint_id))
    .execute(&mut *conn)
    .await
    .expect("bump format_version");
    assert_eq!(
        tasks
            .list_checkpoint_files(CheckpointFileCaller::Scope(&case.scope), task_id, None, 10)
            .await
            .expect_err("incompatible format list")
            .code(),
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE
    );
}
