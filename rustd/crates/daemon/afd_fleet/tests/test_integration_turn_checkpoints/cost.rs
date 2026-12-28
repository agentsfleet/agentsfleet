//! Statement, pool-checkout, and guardrail proofs for turn checkpoint
//! write-cycle folding (`objects`, `transfer`, `pages`, `commit`).

use af_core::{error_code, etag::sha256_hex};
use af_wire::{
    durable_task::{
        CheckpointCipher, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointObject,
        CheckpointPage, CheckpointPlaintext, CheckpointTier, CheckpointTransferPurpose,
        CheckpointUpload,
    },
    run::{
        CheckpointOperationId, TurnCheckpointAbandon, TurnCheckpointAction as Action,
        TurnCheckpointAuthorize, TurnCheckpointCommit, TurnCheckpointObjects,
        TurnCheckpointPageRead, TurnCheckpointPageWrite, TurnCheckpointPlan, TurnCheckpointRead,
        TurnCheckpointRef, TurnCheckpointResponse as Response, TurnCheckpointUploads,
        TurnPrivateRoot, TurnResume, TurnWorkspace,
    },
};
use afd_db::{
    config::DbRole,
    test_util::statements::{self, Ran, Window, transactions_begun},
};
use afd_fleet::run::{RunLimits, save_ceilings::SaveCeilings};

use super::{
    Case, Checked,
    custody::code,
    files::CONTENT,
    lifecycle::isolated,
    publication::root,
    sandbox,
    storage::{self, Files},
};
use crate::support::Fixtures;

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

async fn assert_objects_and_uploads_cost(
    files: &Files,
    owner: &afd_db::Db,
    reference: &TurnCheckpointRef,
) -> Checked<CheckpointObject> {
    let first = CheckpointPlaintext {
        sha256: sha256_hex(CONTENT),
        size: u64::try_from(CONTENT.len())?,
        kind: "file".into(),
    };
    // First Objects registration creates the workspace key: 15 -> 12 SQL (-3: insert+bytes, refs+protect, fresh_clock).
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

    // Warm-key Objects registration (new non-empty): 13 -> 10 SQL (-3).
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

    // Objects registration with `new` empty (already registered): 11 -> 9 SQL (-2: refs+protect, fresh_clock).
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

    // Transfer::Uploads: 11 -> 8 SQL (5 -> 2 post-lock: single scoped + single UPDATE freeze_and_protect).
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

async fn assert_page_write_and_commit_cost(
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

    // PageWrite fresh: 8 -> 6 SQL (3 -> 1 post-validate).
    let (Response::PageWritten(_), ran, acq, tx) =
        measure(files, owner, write_action.clone()).await?
    else {
        return Err("page write fresh".into());
    };
    assert_eq!((ran.total(), acq, tx), (6, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // PageWrite replay: 7 -> 6 SQL (2 -> 1 post-validate).
    let (Response::PageWritten(_), ran, acq, tx) = measure(files, owner, write_action).await?
    else {
        return Err("page write replay".into());
    };
    assert_eq!((ran.total(), acq, tx), (6, 1, 1), "{:?}", ran.statements());

    // Commit normal pending (files, save_refusal_open == false): 16 -> 10 SQL (7 -> 1 publish tail).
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

    // Commit replay (plan.ready == true): 7 -> 4 SQL (3 -> 0 post-pin; skips Plan::load, notice, fresh_clock).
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
    let object = assert_objects_and_uploads_cost(&files, &owner, &reference).await?;
    let (saved, ancestor_page_id) = assert_page_write_and_commit_cost(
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

    // PageRead (own page): 6 -> 5 SQL (2 -> 1 post-lock).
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

    // PageRead (chained ancestor via chain_page.sql): 6 -> 5 SQL (2 -> 1 post-lock).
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

    // Transfer::Authorize(Restore): 9 -> 8 SQL (3 -> 2 post-lock).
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

async fn commit_api_only(
    files: &Files,
    owner: &afd_db::Db,
    api_root: &TurnPrivateRoot,
    expected_head: Option<CheckpointOperationId>,
    empty_manifest: &str,
) -> Checked<(TurnResume, Ran, u64, u64)> {
    let mut begin_cmd = files.case.command();
    if let Action::Begin(begin_body) = &mut begin_cmd.action {
        begin_body.expected_head = expected_head;
        begin_body.history_digest = sha256_hex(api_root.history.as_bytes());
    }
    let Response::Begun(plan) = files.execute(begin_cmd.action).await? else {
        return Err("api begin".into());
    };
    let (Response::Committed(saved), ran, acq, tx) = measure(
        files,
        owner,
        Action::Commit(TurnCheckpointCommit {
            checkpoint: TurnCheckpointRef {
                checkpoint_id: plan.checkpoint_id,
                pin_id: CheckpointOperationId(plan.pin.id),
            },
            root: api_root.clone(),
            manifest_root: empty_manifest.to_owned(),
            folds: Vec::new(),
            uploaded: Vec::new(),
        }),
    )
    .await?
    else {
        return Err("api commit".into());
    };
    Ok((*saved, ran, acq, tx))
}

async fn open_turn_refusal_streak(
    files: &Files,
    expected_head: CheckpointOperationId,
    charged_100: u64,
) -> Checked {
    let mut big_begin = files.case.command();
    if let Action::Begin(begin_body) = &mut big_begin.action {
        begin_body.expected_head = Some(expected_head);
        begin_body.workspace = TurnWorkspace::Files {
            toolbox_digest: "a".repeat(64),
            sandbox: sandbox(),
        };
        begin_body.page_count = 1;
        begin_body.entry_count = 1;
        begin_body.logical_bytes = 101;
        begin_body.new_bytes = 10 * charged_100;
    }
    let Response::Begun(big_plan) = files.execute(big_begin.action).await? else {
        return Err("big begin".into());
    };
    let big_ref = TurnCheckpointRef {
        checkpoint_id: big_plan.checkpoint_id,
        pin_id: CheckpointOperationId(big_plan.pin.id),
    };
    let refused = files
        .execute(Action::Objects(TurnCheckpointObjects {
            checkpoint: big_ref.clone(),
            objects: vec![CheckpointPlaintext {
                sha256: sha256_hex(b"oversize"),
                size: 101,
                kind: "file".into(),
            }],
        }))
        .await;
    assert_eq!(code(refused), Some(error_code::RUN_CHECKPOINT_LIMIT));
    files
        .execute(Action::Abandon(TurnCheckpointAbandon {
            checkpoint: big_ref,
        }))
        .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_turn_checkpoint_commit_save_refusal_resumption_cost() -> Checked {
    let mut case = Case::with_fixtures(Fixtures::create_isolated().await).await?;
    let owner = case.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let charged_100 = af_chunk_store::stored_ceiling(100, CheckpointCipher::default());
    case.runs = case.runs.clone().with_limits(RunLimits {
        save_ceilings: SaveCeilings {
            turn: charged_100,
            ..SaveCeilings::default()
        },
        ..RunLimits::default()
    });
    let files = Files::for_case(case).await?;
    let api_root = root(&files.case, TurnWorkspace::ApiOnly);
    let empty_manifest =
        af_crypto::checkpoint_digest::manifest_root(std::iter::empty::<(&str, &str)>());

    // First API-only commit (creates workspace key, save_refusal_open == false): 14 -> 8 SQL (-6).
    let (first_saved, ran, acq, tx) =
        commit_api_only(&files, &owner, &api_root, None, &empty_manifest).await?;
    assert_eq!((ran.total(), acq, tx), (8, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // Warm-key API-only commit (save_refusal_open == false): 12 -> 6 SQL (-6).
    let (second_saved, ran, acq, tx) = commit_api_only(
        &files,
        &owner,
        &api_root,
        Some(first_saved.checkpoint_id),
        &empty_manifest,
    )
    .await?;
    assert_eq!((ran.total(), acq, tx), (6, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    open_turn_refusal_streak(&files, second_saved.checkpoint_id.clone(), charged_100).await?;

    // Commit with save_refusal_open == true: 13 -> 8 SQL (8 -> 3 publish tail: publish.sql + record_on + fresh_clock).
    let (_, ran, acq, tx) = commit_api_only(
        &files,
        &owner,
        &api_root,
        Some(second_saved.checkpoint_id),
        &empty_manifest,
    )
    .await?;
    assert_eq!((ran.total(), acq, tx), (8, 1, 1), "{:?}", ran.statements());
    // Guardrail 2: rare save_refusal_open branch MUST re-read fresh_clock.sql via owner.commit() after record_on.
    assert_eq!(standalone_clock_calls(&ran), 1);

    let notices: Vec<String> = sqlx::query_scalar(
        "SELECT request_json ->> 'kind' FROM loops.done_turns
         WHERE fleet_id = $1 AND kind = 'activity'
           AND request_json ->> 'kind' IN ('save_refused_for_size', 'save_resumed')
         ORDER BY created_at, id",
    )
    .bind(&files.case.acquired.fleet_id)
    .fetch_all(&mut *files.case.fixtures.database.acquire().await?)
    .await?;
    assert_eq!(notices, ["save_refused_for_size", "save_resumed"]);

    owner.close().await;
    files.finish().await;
    Ok(())
}
