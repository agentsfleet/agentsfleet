//! Multi-page manifests batch page and object verification across full and delta
//! generations while preserving cross-page order, chunk deduplication and every refusal.

use super::{
    Checked,
    custody::{code, files_mode},
    files::upload_bytes,
    manifest::Pending,
    publication::root,
    storage::{self, Files},
};
use af_core::{error_code, id::Uuid7};
use af_wire::{
    durable_task::{
        CheckpointCipher, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointPlaintext,
        CheckpointTier,
    },
    run::{
        CheckpointOperationId, TurnCheckpointAction as Action, TurnCheckpointCommit,
        TurnCheckpointObjects, TurnCheckpointPageRead, TurnCheckpointRead, TurnCheckpointRef,
        TurnCheckpointResponse as Response, TurnResume,
    },
};

fn file_entry(path: &str, size: u64, objects: Vec<String>) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size,
        content: CheckpointContent::Chunked { objects },
        tier: CheckpointTier::Required,
    })
}

fn directory(path: &str) -> CheckpointEntry {
    CheckpointEntry::Directory {
        path: path.to_owned(),
    }
}

async fn begin_plan(
    files: &Files,
    (expected_head, parent): (Option<CheckpointOperationId>, Option<CheckpointOperationId>),
    (page_count, entry_count): (u32, u32),
    (logical_bytes, new_bytes): (u64, u64),
) -> Checked<Pending> {
    let workspace = files_mode();
    let history = root(&files.case, workspace.clone());
    let mut command = files.case.command();
    let Action::Begin(begin) = &mut command.action else {
        return Err("begin command".into());
    };
    begin.workspace = workspace;
    begin.expected_head = expected_head;
    begin.parent = parent;
    begin.history_digest = af_core::etag::sha256_hex(history.history.as_bytes());
    begin.page_count = page_count;
    begin.entry_count = entry_count;
    begin.logical_bytes = logical_bytes;
    begin.new_bytes = new_bytes;
    let Response::Begun(plan) = files.execute(command.action).await? else {
        return Err("begun plan".into());
    };
    Ok(Pending {
        reference: TurnCheckpointRef {
            checkpoint_id: plan.checkpoint_id.clone(),
            pin_id: CheckpointOperationId(plan.pin.id.clone()),
        },
        plan: *plan,
        root: history,
    })
}

async fn upload_chunks(
    files: &Files,
    reference: &TurnCheckpointRef,
    payloads: &[Vec<u8>],
) -> Checked<Vec<String>> {
    let objects = payloads
        .iter()
        .map(|body| {
            Ok(CheckpointPlaintext {
                sha256: af_core::etag::sha256_hex(body),
                size: u64::try_from(body.len())?,
                kind: "file".into(),
            })
        })
        .collect::<Checked<Vec<_>>>()?;
    let Response::Objects(registered) = files
        .execute(Action::Objects(TurnCheckpointObjects {
            checkpoint: reference.clone(),
            objects,
        }))
        .await?
    else {
        return Err("registered objects".into());
    };
    let mut ids = Vec::with_capacity(registered.len());
    for (object, body) in registered.iter().zip(payloads) {
        let encrypted = storage::encrypt(&files.case.acquired.workspace_id, object, body)?;
        upload_bytes(files, reference, object, encrypted).await?;
        ids.push(object.object_id.clone());
    }
    Ok(ids)
}

async fn write_pages(
    pending: &Pending,
    files: &Files,
    pages: Vec<Vec<CheckpointEntry>>,
) -> Checked<Vec<(String, String)>> {
    let mut digests = Vec::with_capacity(pages.len());
    for (number, (page_id, entries)) in pending.plan.page_ids.iter().zip(pages).enumerate() {
        digests.push(
            pending
                .write(files, page_id.clone(), u32::try_from(number)?, entries)
                .await?,
        );
    }
    Ok(digests)
}

async fn commit_with_uploads(
    pending: &Pending,
    files: &Files,
    digests: &[(String, String)],
    uploaded: Vec<String>,
) -> Checked<Response> {
    let manifest_root = af_crypto::checkpoint_digest::manifest_root(
        digests
            .iter()
            .map(|(id, digest)| (id.as_str(), digest.as_str())),
    );
    files
        .execute(Action::Commit(TurnCheckpointCommit {
            checkpoint: pending.reference.clone(),
            root: pending.root.clone(),
            manifest_root,
            folds: Vec::new(),
            uploaded: uploaded.into_iter().map(CheckpointOperationId).collect(),
        }))
        .await
}

async fn assert_restored_pages(files: &Files, saved: &TurnResume, count: usize) -> Checked {
    let Response::Read(read) = files
        .execute(Action::Read(TurnCheckpointRead {
            descriptor: Box::new(saved.clone()),
        }))
        .await?
    else {
        return Err("reader custody".into());
    };
    assert_eq!(read.page_ids.len(), count);
    let reader_ref = TurnCheckpointRef {
        checkpoint_id: saved.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(read.pin.id),
    };
    for (idx, page_id) in read.page_ids.iter().enumerate() {
        let Response::PageRead(page) = files
            .execute(Action::PageRead(TurnCheckpointPageRead {
                checkpoint: reader_ref.clone(),
                page_id: page_id.clone(),
            }))
            .await?
        else {
            return Err("restored page".into());
        };
        assert_eq!(page.page_number, u32::try_from(idx)?);
    }
    Ok(())
}

#[tokio::test]
async fn multi_page_manifest_with_shared_chunks_commits_and_restores_in_order() -> Checked {
    let files = Files::new().await?;
    let shared = b"shared-chunk-across-pages".to_vec();
    let mut payloads = vec![shared.clone()];
    for idx in 0..10_usize {
        payloads.push(format!("unique-page-payload-{idx:02}").into_bytes());
    }
    let new_bytes: u64 = payloads
        .iter()
        .map(|b| af_chunk_store::stored_ceiling(b.len() as u64, CheckpointCipher::Aes256Gcm))
        .sum();
    // 10 pages: each page has its unique file, plus pages 0 and 9 both reuse `shared`.
    let logical_bytes: u64 = payloads.iter().skip(1).map(|b| b.len() as u64).sum::<u64>()
        + 2 * u64::try_from(shared.len())?;
    let pending = begin_plan(&files, (None, None), (10, 12), (logical_bytes, new_bytes)).await?;
    let ids = upload_chunks(&files, &pending.reference, &payloads).await?;
    let shared_id = ids.first().ok_or("shared chunk")?;
    let mut pages = Vec::with_capacity(10);
    for (idx, (body, id)) in payloads.iter().skip(1).zip(ids.iter().skip(1)).enumerate() {
        let mut entries = vec![file_entry(
            &format!("p{idx:02}_a.txt"),
            u64::try_from(body.len())?,
            vec![id.clone()],
        )];
        if idx == 0 || idx == 9 {
            entries.push(file_entry(
                &format!("p{idx:02}_shared.txt"),
                u64::try_from(shared.len())?,
                vec![shared_id.clone()],
            ));
        }
        pages.push(entries);
    }
    let digests = write_pages(&pending, &files, pages).await?;
    let Response::Committed(saved) = commit_with_uploads(&pending, &files, &digests, ids).await?
    else {
        return Err("committed 10-page manifest".into());
    };
    assert_restored_pages(&files, &saved, 10).await?;
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn multi_page_delta_manifest_resolves_entries_across_pages() -> Checked {
    let files = Files::new().await?;
    let base_pages = vec![
        vec![directory("a"), directory("b")],
        vec![directory("c"), directory("d")],
    ];
    let base = begin_plan(&files, (None, None), (2, 4), (0, 0)).await?;
    let base_digests = write_pages(&base, &files, base_pages).await?;
    let Response::Committed(base_saved) = base.commit(&files, &base_digests).await? else {
        return Err("committed base".into());
    };

    let delta_chunk = b"delta-page-file-content".to_vec();
    let charge =
        af_chunk_store::stored_ceiling(delta_chunk.len() as u64, CheckpointCipher::Aes256Gcm);
    let head_id = Some(base_saved.checkpoint_id.clone());
    // Delta removes `b`, keeps `a, c, d`, adds `e` and `f.txt` -> 5 resolved entries.
    let delta = begin_plan(
        &files,
        (head_id.clone(), head_id),
        (3, 5),
        (u64::try_from(delta_chunk.len())?, charge),
    )
    .await?;
    let uploaded =
        upload_chunks(&files, &delta.reference, std::slice::from_ref(&delta_chunk)).await?;
    let delta_pages = vec![
        vec![CheckpointEntry::Remove { path: "b".into() }],
        vec![directory("e")],
        vec![file_entry(
            "f.txt",
            u64::try_from(delta_chunk.len())?,
            uploaded.clone(),
        )],
    ];
    let delta_digests = write_pages(&delta, &files, delta_pages).await?;
    let Response::Committed(delta_saved) =
        commit_with_uploads(&delta, &files, &delta_digests, uploaded).await?
    else {
        return Err("committed 3-page delta".into());
    };
    assert_restored_pages(&files, &delta_saved, 3).await?;
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn manifest_batch_refuses_missing_page_row_and_accepts_empty_page_list() -> Checked {
    let files = Files::new().await?;
    let pages = vec![
        vec![directory("a")],
        vec![directory("b")],
        vec![directory("c")],
    ];
    let pending = Pending::new(&files, &pages).await?;
    let digests = write_pages(&pending, &files, pages).await?;
    let missing_id = Uuid7::parse(&pending.plan.page_ids.get(2).ok_or("third page")?.0)?;
    let mut conn = files.case.fixtures.database.acquire().await?;
    sqlx::query("DELETE FROM runner.checkpoint_pages WHERE id = $1")
        .bind(&missing_id)
        .execute(&mut *conn)
        .await?;
    assert_eq!(
        code(pending.commit(&files, &digests).await),
        Some(error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    pending.abandon(&files).await?;

    // Empty `page_ids` on a workspace plan skips `pages_read.sql` and commits empty manifest.
    let empty_plan = Pending::new(&files, &[Vec::new()]).await?;
    sqlx::query("UPDATE runner.checkpoints SET page_ids = '{}' WHERE id = $1")
        .bind(Uuid7::parse(&empty_plan.plan.checkpoint_id.0)?)
        .execute(&mut *conn)
        .await?;
    drop(conn);
    let Response::Committed(_) = empty_plan.commit(&files, &[]).await? else {
        return Err("empty workspace page list committed".into());
    };
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn multi_page_commit_refuses_unverified_and_unscoped_chunks_on_later_pages() -> Checked {
    let files = Files::new().await?;
    let payload = b"unverified-second-page".to_vec();
    let charge = af_chunk_store::stored_ceiling(payload.len() as u64, CheckpointCipher::Aes256Gcm);
    let pending = begin_plan(
        &files,
        (None, None),
        (2, 2),
        (u64::try_from(payload.len())?, charge),
    )
    .await?;
    let uploaded =
        upload_chunks(&files, &pending.reference, std::slice::from_ref(&payload)).await?;
    let pages = vec![
        vec![directory("a")],
        vec![file_entry(
            "b.txt",
            u64::try_from(payload.len())?,
            uploaded.clone(),
        )],
    ];
    let digests = write_pages(&pending, &files, pages).await?;
    // Commit without listing `uploaded` leaves the chunk unverified -> Incompatible.
    assert_eq!(
        code(pending.commit(&files, &digests).await),
        Some(error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    // Removing its object ref turns the same chunk unscoped -> Conflict.
    let mut conn = files.case.fixtures.database.acquire().await?;
    let uploaded_id = uploaded.first().ok_or("uploaded chunk")?;
    sqlx::query("DELETE FROM runner.checkpoint_object_refs WHERE checkpoint_object_id = $1")
        .bind(Uuid7::parse(uploaded_id)?)
        .execute(&mut *conn)
        .await?;
    drop(conn);
    assert_eq!(
        code(pending.commit(&files, &digests).await),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    files.finish().await;
    Ok(())
}
