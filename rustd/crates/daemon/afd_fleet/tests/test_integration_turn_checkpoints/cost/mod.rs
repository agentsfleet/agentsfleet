//! Statement, pool-checkout, and guardrail proofs for turn checkpoint
//! write-cycle folding (`objects`, `transfer`, `pages`, `commit`).

mod refusal_resumption;
mod stages;

use af_core::etag::sha256_hex;
use af_wire::{
    durable_task::{CheckpointCipher, CheckpointEntry, CheckpointPage, CheckpointTransferPurpose},
    run::{
        CheckpointOperationId, TurnCheckpointAction as Action, TurnCheckpointAuthorize,
        TurnCheckpointCommit, TurnCheckpointPageRead, TurnCheckpointPageWrite, TurnCheckpointPlan,
        TurnCheckpointRead, TurnCheckpointRef, TurnCheckpointResponse as Response, TurnPrivateRoot,
        TurnResume, TurnWorkspace,
    },
};
use afd_db::{
    config::DbRole,
    test_util::statements::{self, Ran, Window, transactions_begun},
};

use super::{
    Checked, files::CONTENT, lifecycle::isolated, publication::root, sandbox, storage::Files,
};

fn standalone_clock_calls(ran: &Ran) -> u64 {
    ran.statements()
        .iter()
        .filter(|(sql, _)| sql.trim().eq_ignore_ascii_case("SELECT clock_timestamp()"))
        .map(|(_, calls)| *calls)
        .sum()
}

async fn measure(
    files: &Files,
    owner: &afd_db::Db,
    action: Action,
) -> Checked<(Response, Ran, u64, u64)> {
    let db = &files.case.fixtures.database;
    let acq_before = db.acquires();
    let tx_before = transactions_begun(owner).await;
    let window = Window::open(owner).await;
    let response = files.execute(action).await?;
    let ran = window.close().await;
    let acquires = db.acquires() - acq_before;
    let tx = transactions_begun(owner).await - tx_before;
    Ok((response, ran, acquires, tx))
}

async fn commit_delta(
    files: &Files,
    parent: &TurnResume,
) -> Checked<(TurnResume, CheckpointOperationId)> {
    let workspace = TurnWorkspace::Files {
        toolbox_digest: "a".repeat(64),
        sandbox: sandbox(),
    };
    let delta_history = root(&files.case, workspace.clone());
    let mut delta_begin = files.case.command();
    let Action::Begin(begin_body) = &mut delta_begin.action else {
        return Err("begin".into());
    };
    begin_body.workspace = workspace;
    begin_body.expected_head = Some(parent.checkpoint_id.clone());
    begin_body.parent = Some(parent.checkpoint_id.clone());
    begin_body.history_digest = sha256_hex(delta_history.history.as_bytes());
    begin_body.page_count = 1;
    begin_body.entry_count = 2;
    begin_body.logical_bytes = u64::try_from(CONTENT.len())?;
    let Response::Begun(delta_plan) = files.execute(delta_begin.action).await? else {
        return Err("delta begin".into());
    };
    let delta_ref = TurnCheckpointRef {
        checkpoint_id: delta_plan.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(delta_plan.pin.id.clone()),
    };
    let delta_page_id = delta_plan.page_ids.first().ok_or("delta page")?.clone();
    let delta_page = CheckpointPage {
        page_number: 0,
        entries: vec![CheckpointEntry::Directory { path: "dir".into() }],
        history_objects: Vec::new(),
        cache_trimmed: false,
    };
    let delta_digest = sha256_hex(&serde_json::to_vec(&delta_page)?);
    files
        .execute(Action::PageWrite(TurnCheckpointPageWrite {
            checkpoint: delta_ref.clone(),
            page_id: delta_page_id.clone(),
            digest: delta_digest.clone(),
            contents: delta_page,
        }))
        .await?;
    let delta_manifest = af_crypto::checkpoint_digest::manifest_root([(
        delta_page_id.0.as_str(),
        delta_digest.as_str(),
    )]);
    let Response::Committed(delta_saved) = files
        .execute(Action::Commit(TurnCheckpointCommit {
            checkpoint: delta_ref,
            root: delta_history,
            manifest_root: delta_manifest,
            folds: Vec::new(),
            uploaded: Vec::new(),
        }))
        .await?
    else {
        return Err("delta commit".into());
    };
    Ok((*delta_saved, delta_page_id))
}

async fn begin_with_budget(
    files: &Files,
    extra_bytes: u64,
) -> Checked<(TurnCheckpointPlan, TurnPrivateRoot)> {
    let workspace = TurnWorkspace::Files {
        toolbox_digest: "a".repeat(64),
        sandbox: sandbox(),
    };
    let history = root(&files.case, workspace.clone());
    let mut command = files.case.command();
    let Action::Begin(begin) = &mut command.action else {
        return Err("begin command".into());
    };
    begin.workspace = workspace;
    begin.history_digest = sha256_hex(history.history.as_bytes());
    begin.page_count = 1;
    begin.entry_count = 1;
    begin.logical_bytes = u64::try_from(CONTENT.len())?;
    begin.new_bytes =
        af_chunk_store::stored_ceiling(u64::try_from(CONTENT.len())?, CheckpointCipher::default())
            + af_chunk_store::stored_ceiling(extra_bytes, CheckpointCipher::default());
    let Response::Begun(plan) = files.execute(command.action).await? else {
        return Err("allocated plan".into());
    };
    Ok((*plan, history))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_turn_checkpoint_write_cycle_cost() -> Checked {
    let files = isolated().await?;
    let owner = files.case.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let (plan, history) = begin_with_budget(&files, 21).await?;
    let reference = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(plan.pin.id.clone()),
    };
    let object = stages::assert_objects_and_uploads_cost(&files, &owner, &reference).await?;
    let (saved, ancestor_page_id) = stages::assert_page_write_and_commit_cost(
        &files,
        &owner,
        &plan,
        &history,
        &reference,
        &object.object_id,
    )
    .await?;

    let (delta_saved, own_page_id) = commit_delta(&files, &saved).await?;
    let Response::Read(read_saved) = files
        .execute(Action::Read(TurnCheckpointRead {
            descriptor: Box::new(delta_saved.clone()),
        }))
        .await?
    else {
        return Err("read".into());
    };
    let reader_ref = TurnCheckpointRef {
        checkpoint_id: delta_saved.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(read_saved.pin.id.clone()),
    };

    // PageRead (own page) uses 5 SQL statements with 1 post-lock statement.
    let (Response::PageRead(_), ran, acq, tx) = measure(
        &files,
        &owner,
        Action::PageRead(TurnCheckpointPageRead {
            checkpoint: reader_ref.clone(),
            page_id: own_page_id,
        }),
    )
    .await?
    else {
        return Err("page read own".into());
    };
    assert_eq!((ran.total(), acq, tx), (5, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // PageRead (chained ancestor via chain_page.sql) uses 5 SQL statements with 1 post-lock statement.
    let (Response::PageRead(_), ran, acq, tx) = measure(
        &files,
        &owner,
        Action::PageRead(TurnCheckpointPageRead {
            checkpoint: reader_ref.clone(),
            page_id: ancestor_page_id,
        }),
    )
    .await?
    else {
        return Err("page read chain".into());
    };
    assert_eq!((ran.total(), acq, tx), (5, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // Transfer::Authorize(Restore) uses 8 SQL statements with 2 post-lock statements.
    let (Response::Authorized(_), ran, acq, tx) = measure(
        &files,
        &owner,
        Action::Authorize(TurnCheckpointAuthorize {
            checkpoint: reader_ref,
            purpose: CheckpointTransferPurpose::Restore,
            object_ids: vec![CheckpointOperationId(object.object_id)],
        }),
    )
    .await?
    else {
        return Err("authorize".into());
    };
    assert_eq!((ran.total(), acq, tx), (8, 3, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    owner.close().await;
    files.finish().await;
    Ok(())
}
