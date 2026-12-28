//! API-only commit and save-refusal resumption statement cost proofs for turn
//! checkpoints.

use af_core::{error_code, etag::sha256_hex};
use af_wire::{
    durable_task::{CheckpointCipher, CheckpointPlaintext},
    run::{
        CheckpointOperationId, TurnCheckpointAbandon, TurnCheckpointAction as Action,
        TurnCheckpointCommit, TurnCheckpointObjects, TurnCheckpointRef,
        TurnCheckpointResponse as Response, TurnPrivateRoot, TurnResume, TurnWorkspace,
    },
};
use afd_db::{
    config::DbRole,
    test_util::statements::{self, Ran},
};
use afd_fleet::run::{RunLimits, save_ceilings::SaveCeilings};

use super::{
    super::{Case, Checked, custody::code, publication::root, sandbox, storage::Files},
    measure, standalone_clock_calls,
};
use crate::support::Fixtures;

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

    // First API-only commit creates the workspace key with save_refusal_open == false (8 SQL).
    let (first_saved, ran, acq, tx) =
        commit_api_only(&files, &owner, &api_root, None, &empty_manifest).await?;
    assert_eq!((ran.total(), acq, tx), (8, 1, 1), "{:?}", ran.statements());
    assert_eq!(standalone_clock_calls(&ran), 0);

    // Warm-key API-only commit with save_refusal_open == false executes 6 SQL statements.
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

    // Commit clearing an open save refusal runs publish.sql, record_on, and fresh_clock (8 SQL).
    let (_, ran, acq, tx) = commit_api_only(
        &files,
        &owner,
        &api_root,
        Some(second_saved.checkpoint_id),
        &empty_manifest,
    )
    .await?;
    assert_eq!((ran.total(), acq, tx), (8, 1, 1), "{:?}", ran.statements());
    // The rare save_refusal_open branch re-reads fresh_clock.sql via owner.commit() after record_on.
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
