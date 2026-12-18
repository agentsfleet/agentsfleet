//! Durable upload store integration proofs against live Postgres and an HTTPS S3 fixture.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

mod fixture;
mod paused_bucket;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::{error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{CheckpointMaintenanceCursor, DurableTaskLifecycle as _};
use afd_fleet::upload::{UploadConflictKind, Uploads};
use tokio::sync::Barrier;

use fixture::{Fixture, pdf_bytes};
use paused_bucket::PausedBucket;

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_file_lands_in_the_bucket_with_verified_digest_and_type() {
    let bucket = PausedBucket::start().await;
    let fx = Fixture::setup(bucket.client.clone(), None).await;
    let body = pdf_bytes(1024 * 1024);
    let expected_sha = af_core::etag::sha256_hex(&body);
    let op = mint_id();

    let stored = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("q3.pdf"), body.clone()))
        .await
        .expect("store");
    assert_eq!(stored.name.as_deref(), Some("q3.pdf"));
    assert_eq!(stored.media_type, "application/pdf");
    assert_eq!(stored.size_bytes, 1024 * 1024);
    assert_eq!(stored.sha256, expected_sha);

    let key = format!(
        "/checkpoint-test/workspaces/{}/objects/{}",
        fx.workspace_id, stored.id
    );
    let bucket_bytes = bucket.objects.lock().expect("objects").get(&key).cloned();
    assert_eq!(bucket_bytes, Some(body));

    let link = fx
        .uploads
        .sign_download(&fx.workspace_id, &stored.id, Duration::from_secs(60))
        .await
        .expect("sign")
        .expect("configured");
    assert!(link.contains(&stored.id.to_string()));
    let listed = fx
        .uploads
        .list_by_ids(
            &fx.workspace_id,
            &fx.fleet_id,
            std::slice::from_ref(&stored.id),
        )
        .await
        .expect("list");
    assert_eq!(listed, vec![stored.clone()]);
    let for_fleet = fx
        .uploads
        .list_for_fleet(&fx.workspace_id, &fx.fleet_id)
        .await
        .expect("list for fleet");
    assert_eq!(for_fleet, vec![stored]);
    fx.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unconfigured_or_oversize_upload_is_refused() {
    let fx = Fixture::start().await;
    let unconfigured = Uploads::new(fx.db.clone(), None, Entropy::new());
    assert!(!unconfigured.is_configured());
    let err = unconfigured
        .store_part(fx.input(&mint_id(), 0, Some("a.txt"), b"hi".to_vec()))
        .await
        .expect_err("503");
    assert_eq!(err.code(), error_code::UPLOAD_STORAGE_UNAVAILABLE);

    let big = fx
        .uploads
        .store_part(fx.input(
            &mint_id(),
            0,
            Some("big.bin"),
            vec![0_u8; 20 * 1024 * 1024 + 1],
        ))
        .await
        .expect_err("413");
    assert_eq!(big.code(), error_code::PAYLOAD_TOO_LARGE);
    fx.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_bucket_write_leaves_a_row_no_turn_can_name() {
    let fx = Fixture::start().await;
    fx.server.as_ref().expect("server").refuse_put(1);
    let err = fx
        .uploads
        .store_part(fx.input(&mint_id(), 0, Some("q3.pdf"), pdf_bytes(64)))
        .await
        .expect_err("bucket 503 refused");
    assert_eq!(err.code(), error_code::UPLOAD_STORAGE_UNAVAILABLE);

    let mut conn = fx.db.acquire().await.expect("conn");
    let row: (Uuid7, bool) = sqlx::query_as(
        "SELECT id, stored_at IS NULL FROM fleet.uploads WHERE workspace_id = $1 AND fleet_id = $2",
    )
    .bind(&fx.workspace_id)
    .bind(&fx.fleet_id)
    .fetch_one(&mut *conn)
    .await
    .expect("unmarked row exists");
    assert!(row.1, "failed bucket write must leave stored_at NULL");
    drop(conn);

    let listed = fx
        .uploads
        .list_by_ids(&fx.workspace_id, &fx.fleet_id, &[row.0])
        .await
        .expect("list");
    assert!(listed.is_empty(), "unmarked row must not appear as stored");
    fx.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hundred_retries_of_one_file_keep_one_row_and_one_object() {
    let fx = Fixture::start().await;
    let op = mint_id();
    let bytes = b"same bytes for 100 concurrent callers".to_vec();
    let barrier = Arc::new(Barrier::new(100));
    let (in_flight, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));

    let handles: Vec<_> = (0..100)
        .map(|_| {
            let (uploads, input, b, cur, max) = (
                fx.uploads.clone(),
                fx.input(&op, 0, Some("note.txt"), bytes.clone()),
                Arc::clone(&barrier),
                Arc::clone(&in_flight),
                Arc::clone(&peak),
            );
            tokio::spawn(async move {
                b.wait().await;
                max.fetch_max(cur.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                let res = uploads.store_part(input).await;
                cur.fetch_sub(1, Ordering::SeqCst);
                res
            })
        })
        .collect();
    let mut ids = Vec::with_capacity(100);
    for handle in handles {
        ids.push(handle.await.expect("task ok").expect("retry ok").id);
    }
    assert!(peak.load(Ordering::SeqCst) > 1, "callers must contend");
    let first = ids.first().expect("100 callers");
    assert!(ids.iter().all(|id| id == first), "one shared upload_id");
    assert_eq!(fx.object_count(), 1);
    assert_replay_conflicts(&fx, &op, bytes).await;
    fx.finish().await;
}

async fn assert_replay_conflicts(fx: &Fixture, op: &Uuid7, bytes: Vec<u8>) {
    let mut conflict = fx.input(op, 0, Some("note.txt"), b"changed".to_vec());
    let msg_err = fx
        .uploads
        .store_part(conflict.clone())
        .await
        .expect_err("409 message");
    assert_eq!(msg_err.code(), error_code::AGENTSFLEET_OPERATION_CONFLICT);
    conflict.conflict_kind = UploadConflictKind::Create;
    conflict.bytes = bytes;
    conflict.name = Some("renamed.txt".to_owned());
    let create_err = fx
        .uploads
        .store_part(conflict)
        .await
        .expect_err("409 create");
    assert_eq!(create_err.code(), error_code::FLEET_REPLAY);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_fleet_removes_each_uploads_object() {
    let fx = Fixture::start().await;
    let op = mint_id();
    let u1 = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("a.txt"), b"one".to_vec()))
        .await
        .expect("u1");
    let u2 = fx
        .uploads
        .store_part(fx.input(&op, 1, Some("b.txt"), b"two".to_vec()))
        .await
        .expect("u2");
    assert_eq!(fx.object_count(), 2);

    fx.delete_fleet().await;
    let mut conn = fx.db.acquire().await.expect("conn");
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM fleet.uploads WHERE id = ANY($1)), \
                (SELECT count(*) FROM runner.checkpoint_purges WHERE checkpoint_object_id = ANY($1))",
    )
    .bind(&[u1.id.clone(), u2.id.clone()][..])
    .fetch_one(&mut *conn)
    .await
    .expect("counts");
    assert_eq!(counts, (0, 2));
    drop(conn);

    let mut cursor = CheckpointMaintenanceCursor::default();
    let pass1 = fx
        .tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("p1");
    assert_eq!(pass1.purged, 2);
    assert_eq!(fx.object_count(), 0);
    let pass2 = fx
        .tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("p2");
    assert_eq!(pass2.purged, 0);
    fx.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_after_a_lost_mark_marks_the_row_from_the_object_already_stored() {
    let fx = Fixture::start().await;
    let op = mint_id();
    let bytes = b"persisted before mark lost".to_vec();
    let first = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("lost.txt"), bytes.clone()))
        .await
        .expect("first");

    let mut conn = fx.db.acquire().await.expect("conn");
    sqlx::query("UPDATE fleet.uploads SET stored_at = NULL WHERE id = $1")
        .bind(&first.id)
        .execute(&mut *conn)
        .await
        .expect("simulate lost mark");
    drop(conn);

    let retried = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("lost.txt"), bytes))
        .await
        .expect("retry");
    assert_eq!(retried.id, first.id);
    assert_eq!(fx.object_count(), 1);
    let listed = fx
        .uploads
        .list_by_ids(&fx.workspace_id, &fx.fleet_id, &[first.id])
        .await
        .expect("list");
    assert_eq!(listed.len(), 1);
    fx.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fleet_deleted_between_the_row_and_the_write_leaves_no_object() {
    let paused = PausedBucket::start().await;
    let fx = Fixture::setup(paused.client.clone(), None).await;
    paused.arm_pause_next_object_put();
    let store_task = tokio::spawn({
        let uploads = fx.uploads.clone();
        let input = fx.input(&mint_id(), 0, Some("race.pdf"), pdf_bytes(128));
        async move { uploads.store_part(input).await }
    });

    paused.put_arrived.notified().await;
    fx.delete_fleet().await;
    let mut cursor = CheckpointMaintenanceCursor::default();
    let _first = fx
        .tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("p1");
    paused.release_put.notify_one();

    let outcome = store_task.await.expect("join").expect_err("404");
    assert_eq!(outcome.code(), error_code::AGENTSFLEET_NOT_FOUND);
    assert_eq!(paused.objects.lock().expect("objs").len(), 1);

    let second = fx
        .tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("p2");
    assert_eq!(second.purged, 1);
    assert!(paused.objects.lock().expect("objs").is_empty());
    fx.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_list_missing_fleet_deleted_replay_and_unreachable_db_are_handled() {
    let fx = Fixture::start().await;
    let empty = fx
        .uploads
        .list_by_ids(&fx.workspace_id, &fx.fleet_id, &[])
        .await
        .expect("empty");
    assert_eq!(empty, Vec::new());
    let mut missing = fx.input(&mint_id(), 0, Some("a.txt"), b"x".to_vec());
    missing.fleet_id = mint_id();
    assert_eq!(
        fx.uploads.store_part(missing).await.expect_err("fk").code(),
        error_code::AGENTSFLEET_NOT_FOUND
    );

    let (op, bytes) = (mint_id(), b"deleted-after-store".to_vec());
    let stored = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("gone.txt"), bytes.clone()))
        .await
        .expect("store");
    sqlx::query("DELETE FROM fleet.uploads WHERE id = $1")
        .bind(&stored.id)
        .execute(&mut *fx.db.acquire().await.expect("conn"))
        .await
        .expect("delete");
    let gone = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("gone.txt"), bytes))
        .await
        .expect_err("gone");
    assert_eq!(gone.code(), error_code::AGENTSFLEET_NOT_FOUND);

    let dead = fx.dead_uploads();
    dead.store_part(fx.input(&mint_id(), 0, Some("a.txt"), b"x".to_vec()))
        .await
        .expect_err("unreachable db");
    fx.finish().await;
}
