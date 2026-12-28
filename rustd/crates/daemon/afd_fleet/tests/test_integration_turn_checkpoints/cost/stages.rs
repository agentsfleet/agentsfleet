//! Object registration, upload authorization, page write, and commit statement
//! cost checks for turn checkpoints.

use af_core::etag::sha256_hex;
use af_wire::{
    durable_task::{
        CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointObject, CheckpointPage,
        CheckpointPlaintext, CheckpointTier, CheckpointUpload,
    },
    run::{
        CheckpointOperationId, TurnCheckpointAction as Action, TurnCheckpointCommit,
        TurnCheckpointObjects, TurnCheckpointPageWrite, TurnCheckpointPlan, TurnCheckpointRef,
        TurnCheckpointResponse as Response, TurnCheckpointUploads, TurnPrivateRoot, TurnResume,
    },
};

use super::{
    super::{
        Checked,
        files::CONTENT,
        storage::{self, Files},
    },
    measure, standalone_clock_calls,
};

pub(super) async fn assert_objects_and_uploads_cost(
    files: &Files,
    owner: &afd_db::Db,
    reference: &TurnCheckpointRef,
) -> Checked<CheckpointObject> {
    let first = CheckpointPlaintext {
        sha256: sha256_hex(CONTENT),
        size: u64::try_from(CONTENT.len())?,
        kind: "file".into(),
    };
    // First Objects registration creates the workspace key and folds insert+bytes and refs+protect into 12 SQL.
    let (Response::Objects(mut registered), ran, acq, tx) = measure(
        files,
        owner,
        Action::Objects(TurnCheckpointObjects {
            checkpoint: reference.clone(),
            objects: vec![first.clone()],
        }),
    )
    .await?
    else {
        return Err("objects new".into());
    };
    let object = registered.pop().ok_or("object")?;
    assert_eq!((ran.total(), acq, tx), (12, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // Warm-key Objects registration with a new object uses 10 SQL statements.
    let second = CheckpointPlaintext {
        sha256: sha256_hex(b"second-warm-key-chunk"),
        size: 21,
        kind: "file".into(),
    };
    let (Response::Objects(_), ran, acq, tx) = measure(
        files,
        owner,
        Action::Objects(TurnCheckpointObjects {
            checkpoint: reference.clone(),
            objects: vec![second],
        }),
    )
    .await?
    else {
        return Err("objects warm new".into());
    };
    assert_eq!((ran.total(), acq, tx), (10, 1, 1), "{:?}", ran.statements());

    // Objects registration with an already-registered object uses 9 SQL statements.
    let (Response::Objects(_), ran, acq, tx) = measure(
        files,
        owner,
        Action::Objects(TurnCheckpointObjects {
            checkpoint: reference.clone(),
            objects: vec![first],
        }),
    )
    .await?
    else {
        return Err("objects empty".into());
    };
    assert_eq!((ran.total(), acq, tx), (9, 1, 1), "{:?}", ran.statements());

    // Transfer::Uploads keeps 2 post-lock statements on runner.checkpoint_objects (8 SQL total).
    let ciphertext = storage::encrypt(&files.case.acquired.workspace_id, &object, CONTENT)?;
    let upload = CheckpointUpload {
        object_id: object.object_id.clone(),
        ciphertext_sha256: sha256_hex(&ciphertext),
        ciphertext_length: u64::try_from(ciphertext.len())?,
    };
    let (Response::Uploads(mut authorized), ran, acq, tx) = measure(
        files,
        owner,
        Action::Uploads(TurnCheckpointUploads {
            checkpoint: reference.clone(),
            objects: vec![upload],
        }),
    )
    .await?
    else {
        return Err("uploads".into());
    };
    assert_eq!((ran.total(), acq, tx), (8, 3, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);
    assert_eq!(ran.calls_containing("runner.checkpoint_objects"), 2);
    let uploaded = authorized.pop().ok_or("uploaded obj")?;
    storage::upload(files, &uploaded, ciphertext).await?;
    Ok(object)
}

pub(super) async fn assert_page_write_and_commit_cost(
    files: &Files,
    owner: &afd_db::Db,
    plan: &TurnCheckpointPlan,
    history: &TurnPrivateRoot,
    reference: &TurnCheckpointRef,
    object_id: &str,
) -> Checked<(TurnResume, CheckpointOperationId)> {
    let page_id = plan.page_ids.first().ok_or("page")?.clone();
    let page = CheckpointPage {
        page_number: 0,
        entries: vec![CheckpointEntry::File(CheckpointFile {
            path: "state.txt".into(),
            size: u64::try_from(CONTENT.len())?,
            executable: false,
            content: CheckpointContent::Chunked {
                objects: vec![object_id.to_owned()],
            },
            tier: CheckpointTier::Required,
        })],
        history_objects: Vec::new(),
        cache_trimmed: false,
    };
    let page_digest = sha256_hex(&serde_json::to_vec(&page)?);
    let write_action = Action::PageWrite(TurnCheckpointPageWrite {
        checkpoint: reference.clone(),
        page_id: page_id.clone(),
        digest: page_digest.clone(),
        contents: page,
    });

    // Fresh PageWrite uses 6 SQL statements (1 post-validate statement).
    let (Response::PageWritten(_), ran, acq, tx) =
        measure(files, owner, write_action.clone()).await?
    else {
        return Err("page write fresh".into());
    };
    assert_eq!((ran.total(), acq, tx), (6, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // Replayed PageWrite stays at 6 SQL statements (1 post-validate statement).
    let (Response::PageWritten(_), ran, acq, tx) = measure(files, owner, write_action).await?
    else {
        return Err("page write replay".into());
    };
    assert_eq!((ran.total(), acq, tx), (6, 1, 1), "{:?}", ran.statements());

    // Pending files commit with save_refusal_open == false folds the publish tail into 10 SQL total.
    let manifest_root =
        af_crypto::checkpoint_digest::manifest_root([(page_id.0.as_str(), page_digest.as_str())]);
    let commit_action = Action::Commit(TurnCheckpointCommit {
        checkpoint: reference.clone(),
        root: history.clone(),
        manifest_root,
        folds: Vec::new(),
        uploaded: vec![CheckpointOperationId(object_id.to_owned())],
    });
    let (Response::Committed(saved), ran, acq, tx) =
        measure(files, owner, commit_action.clone()).await?
    else {
        return Err("commit".into());
    };
    assert_eq!((ran.total(), acq, tx), (10, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // Ready-plan commit replay skips Plan::load, notice lookup, and fresh_clock (4 SQL total).
    let (Response::Committed(replayed), ran, acq, tx) =
        measure(files, owner, commit_action).await?
    else {
        return Err("commit replay".into());
    };
    assert_eq!(replayed, saved);
    assert_eq!((ran.total(), acq, tx), (4, 1, 1), "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("request_json"), 0);
    assert_eq!(standalone_clock_calls(&ran), 0);

    Ok((*saved, page_id))
}
