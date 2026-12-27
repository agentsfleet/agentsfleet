//! Post-lock clock folding preserves run, pin and plan expiry refusals across
//! multi-page manifest locks, object-scope locks, pin renewals and custody verbs.

use super::{
    Checked,
    custody::{code, committed, files_mode, reader},
    expiry::release_after_expiry,
    files::{CONTENT, begin, uploaded_chunk},
    manifest::Pending,
    storage::Files,
};
use af_core::{error_code, id::Uuid7};
use af_wire::{
    durable_task::{
        CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointPage, CheckpointPlaintext,
        CheckpointTier,
    },
    run::{
        CheckpointOperationId, TurnCheckpointAction as Action, TurnCheckpointAdopt,
        TurnCheckpointCommit, TurnCheckpointObjects, TurnCheckpointPageWrite,
        TurnCheckpointPinRenew, TurnCheckpointRef, TurnCheckpointResponse as Response,
        TurnPrivateRoot, TurnWorkspace,
    },
};
use sqlx::Connection as _;

async fn shorten_run(conn: &mut sqlx::PgConnection, run_id: &Uuid7) -> Checked<jiff::Timestamp> {
    let deadline: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "UPDATE loops.runs
         SET run_expires_at = clock_timestamp() + interval '1400 milliseconds'
         WHERE id = $1
         RETURNING run_expires_at",
    )
    .bind(run_id)
    .fetch_one(conn)
    .await?;
    Ok(deadline.to_jiff())
}

async fn shorten_pin(conn: &mut sqlx::PgConnection, pin_id: &str) -> Checked<jiff::Timestamp> {
    let deadline: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "UPDATE runner.checkpoint_pins
         SET expires_at = clock_timestamp() + interval '1400 milliseconds'
         WHERE id = $1
         RETURNING expires_at",
    )
    .bind(Uuid7::parse(pin_id)?)
    .fetch_one(conn)
    .await?;
    Ok(deadline.to_jiff())
}

async fn expire_pin_now(conn: &mut sqlx::PgConnection, pin_id: &str) -> Checked {
    sqlx::query(
        "UPDATE runner.checkpoint_pins
         SET expires_at = clock_timestamp() - interval '1 second'
         WHERE id = $1",
    )
    .bind(Uuid7::parse(pin_id)?)
    .execute(conn)
    .await?;
    Ok(())
}

async fn stage_verified_chunk_page(
    files: &Files,
) -> Checked<(TurnCheckpointRef, TurnPrivateRoot, String, String)> {
    let (plan, history) = begin(files).await?;
    let reference = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(plan.pin.id.clone()),
    };
    let object = uploaded_chunk(files, &reference).await?;
    let page_id = plan.page_ids.first().ok_or("page")?.clone();
    let page = CheckpointPage {
        page_number: 0,
        entries: vec![CheckpointEntry::File(CheckpointFile {
            path: "a.txt".into(),
            executable: false,
            size: u64::try_from(CONTENT.len())?,
            content: CheckpointContent::Chunked {
                objects: vec![object.object_id.clone()],
            },
            tier: CheckpointTier::Required,
        })],
        history_objects: Vec::new(),
        cache_trimmed: false,
    };
    let digest = af_core::etag::sha256_hex(&serde_json::to_vec(&page)?);
    files
        .execute(Action::PageWrite(TurnCheckpointPageWrite {
            checkpoint: reference.clone(),
            page_id: page_id.clone(),
            digest: digest.clone(),
            contents: page,
        }))
        .await?;
    let manifest_root =
        af_crypto::checkpoint_digest::manifest_root([(page_id.0.as_str(), digest.as_str())]);
    Ok((reference, history, object.object_id, manifest_root))
}

#[tokio::test]
async fn commit_refuses_run_expiry_after_waiting_on_last_manifest_page_lock() -> Checked {
    let files = Files::new().await?;
    let pending = Pending::new(&files, &[Vec::new(), Vec::new(), Vec::new()]).await?;
    let mut digests = Vec::new();
    for (idx, page_id) in pending.plan.page_ids.iter().enumerate() {
        digests.push(
            pending
                .write(&files, page_id.clone(), u32::try_from(idx)?, Vec::new())
                .await?,
        );
    }
    let last_page_id = Uuid7::parse(&pending.plan.page_ids.get(2).ok_or("last page")?.0)?;
    let mut conn = files.case.fixtures.database.acquire().await?;
    let deadline = shorten_run(&mut conn, &files.case.issued.run_id).await?;
    let mut held = conn.begin().await?;
    let blocker: i32 = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM runner.checkpoint_pages WHERE id = $1 FOR UPDATE",
    )
    .bind(&last_page_id)
    .fetch_one(&mut *held)
    .await?;
    let (verdict, released) = tokio::join!(
        pending.commit(&files, &digests),
        release_after_expiry(&files, held, blocker, deadline),
    );
    released?;
    assert_eq!(code(verdict), Some(error_code::RUN_LOST));
    assert!(files.case.counts().await?.3.is_none());
    drop(conn);
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn commit_refuses_run_expiry_after_waiting_on_object_scope_lock() -> Checked {
    let files = Files::new().await?;
    let (reference, history, object_id, manifest_root) = stage_verified_chunk_page(&files).await?;
    // Mark verified so `accept` skips updating it, letting `objects_scope` block on the lock.
    let mut conn = files.case.fixtures.database.acquire().await?;
    sqlx::query("UPDATE runner.checkpoint_objects SET verified_at = now() WHERE id = $1")
        .bind(Uuid7::parse(&object_id)?)
        .execute(&mut *conn)
        .await?;
    let deadline = shorten_run(&mut conn, &files.case.issued.run_id).await?;
    let mut held = conn.begin().await?;
    let blocker: i32 = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM runner.checkpoint_objects WHERE id = $1 FOR UPDATE",
    )
    .bind(Uuid7::parse(&object_id)?)
    .fetch_one(&mut *held)
    .await?;
    let (verdict, released) = tokio::join!(
        files.execute(Action::Commit(TurnCheckpointCommit {
            checkpoint: reference,
            root: history,
            manifest_root,
            folds: Vec::new(),
            uploaded: Vec::new(),
        })),
        release_after_expiry(&files, held, blocker, deadline),
    );
    released?;
    assert_eq!(code(verdict), Some(error_code::RUN_LOST));
    assert!(files.case.counts().await?.3.is_none());
    drop(conn);
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn pin_renew_refuses_pin_and_run_expiry_after_pin_lock_wait() -> Checked {
    for expire_run in [false, true] {
        let files = Files::new().await?;
        let pending = Pending::allocate(&files, &[], TurnWorkspace::ApiOnly, None).await?;
        let mut conn = files.case.fixtures.database.acquire().await?;
        let deadline = if expire_run {
            shorten_run(&mut conn, &files.case.issued.run_id).await?
        } else {
            shorten_pin(&mut conn, &pending.plan.pin.id).await?
        };
        let mut held = conn.begin().await?;
        let blocker: i32 = sqlx::query_scalar(
            "SELECT pg_backend_pid() FROM runner.checkpoint_pins WHERE id = $1 FOR UPDATE",
        )
        .bind(Uuid7::parse(&pending.plan.pin.id)?)
        .fetch_one(&mut *held)
        .await?;
        let (verdict, released) = tokio::join!(
            files.execute(Action::PinRenew(TurnCheckpointPinRenew {
                checkpoint: pending.reference.clone(),
                resource_version: pending.plan.pin.resource_version,
            })),
            release_after_expiry(&files, held, blocker, deadline),
        );
        released?;
        let expected = if expire_run {
            error_code::RUN_LOST
        } else {
            error_code::RUN_CHECKPOINT_CONFLICT
        };
        assert_eq!(code(verdict), Some(expected));
        drop(conn);
        files.finish().await;
    }
    Ok(())
}

#[tokio::test]
async fn pin_renew_replays_idempotently_and_expired_custody_refuses_objects_and_adopt() -> Checked {
    let files = Files::new().await?;
    let pending = Pending::allocate(&files, &[], TurnWorkspace::ApiOnly, None).await?;
    let version = pending.plan.pin.resource_version;
    for _ in 0..2 {
        let Response::PinRenewed(renewed) = files
            .execute(Action::PinRenew(TurnCheckpointPinRenew {
                checkpoint: pending.reference.clone(),
                resource_version: version,
            }))
            .await?
        else {
            return Err("renewed pin".into());
        };
        assert_eq!(renewed.resource_version, version + 1);
    }
    files.finish().await;

    let files = Files::new().await?;
    let (plan, _) = begin(&files).await?;
    let writer_ref = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(plan.pin.id.clone()),
    };
    let mut conn = files.case.fixtures.database.acquire().await?;
    expire_pin_now(&mut conn, &plan.pin.id).await?;
    drop(conn);
    assert_eq!(
        code(
            files
                .execute(Action::Objects(TurnCheckpointObjects {
                    checkpoint: writer_ref,
                    objects: vec![CheckpointPlaintext {
                        sha256: af_core::etag::sha256_hex(CONTENT),
                        size: u64::try_from(CONTENT.len())?,
                        kind: "file".into(),
                    }],
                }))
                .await
        ),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn zero_fold_adoption_succeeds_while_live_and_conflicts_after_reader_pin_expiry() -> Checked {
    let files = Files::new().await?;
    let (_, saved) = committed(&files, files_mode(), None).await?;
    let live_pin = reader(&files, &saved).await?;
    let Response::Adopted(covered) = files
        .execute(Action::Adopt(TurnCheckpointAdopt {
            checkpoint: live_pin.clone(),
        }))
        .await?
    else {
        return Err("adopted zero folds".into());
    };
    assert_eq!(covered, Vec::new());

    let mut conn = files.case.fixtures.database.acquire().await?;
    expire_pin_now(&mut conn, &live_pin.pin_id.0).await?;
    drop(conn);
    assert_eq!(
        code(
            files
                .execute(Action::Adopt(TurnCheckpointAdopt {
                    checkpoint: live_pin,
                }))
                .await
        ),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    files.finish().await;
    Ok(())
}
