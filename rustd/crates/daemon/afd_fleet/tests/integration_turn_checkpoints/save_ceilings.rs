//! A turn save is charged the chunks it must upload: a registration that
//! carries it past the daemon's ceiling is refused and told to the fleet once
//! per streak; the next save that fits says so.

use af_core::error_code;
use af_wire::{
    durable_task::CheckpointPlaintext,
    run::{
        CheckpointOperationId, TurnCheckpointAbandon, TurnCheckpointAction, TurnCheckpointObjects,
        TurnCheckpointRef, TurnCheckpointResponse as Response, TurnWorkspace,
    },
};
use afd_fleet::run::{RunLimits, save_ceilings::SaveCeilings};
use serde_json::json;

use super::{
    Case, Checked,
    custody::code,
    publication::{publish, root},
    sandbox,
    storage::Files,
    turn_store,
};

/// A file save's begin with `new_bytes` to upload.
fn files_begin(case: &Case, new_bytes: u64) -> af_wire::run::TurnCheckpointCommand {
    let mut command = case.command();
    if let TurnCheckpointAction::Begin(begin) = &mut command.action {
        begin.workspace = TurnWorkspace::Files {
            toolbox_digest: "a".repeat(64),
            sandbox: sandbox(),
        };
        begin.page_count = 1;
        begin.entry_count = 1;
        begin.logical_bytes = new_bytes;
        begin.new_bytes = new_bytes;
    }
    command
}

/// The size notices of the case's fleet, oldest first.
async fn notices(case: &Case) -> Checked<Vec<serde_json::Value>> {
    let mut connection = case.fixtures.database.acquire().await?;
    let rows: Vec<sqlx::types::Json<serde_json::Value>> = sqlx::query_scalar(
        "SELECT request_json FROM thread.turns WHERE thread_id = $1 AND kind = 'activity'
         AND request_json ->> 'kind' IN ('save_refused_for_size', 'save_resumed')
         ORDER BY created_at, id",
    )
    .bind(&case.acquired.fleet_id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|mut row| {
            // The instant is the database's own; its presence is the claim.
            if let Some(object) = row.0.as_object_mut() {
                let at = object.remove("first_refused_at");
                assert!(at.is_none_or(|at| at.is_string()));
            }
            row.0
        })
        .collect())
}

/// What a file chunk of `size` plaintext bytes is charged when it is registered.
fn charged(size: u64) -> u64 {
    af_chunk_store::stored_ceiling(size, af_wire::durable_task::CheckpointCipher::default())
}

/// Registers 101 bytes of new content on `checkpoint`, twice, and is refused
/// both times.
async fn oversized_twice(files: &Files, checkpoint: &TurnCheckpointRef) {
    for label in ["first", "second"] {
        let oversized = CheckpointPlaintext {
            sha256: af_core::etag::sha256_hex(label.as_bytes()),
            size: 101,
            kind: "file".into(),
        };
        let registered = files
            .execute(TurnCheckpointAction::Objects(TurnCheckpointObjects {
                checkpoint: checkpoint.clone(),
                objects: vec![oversized],
            }))
            .await;
        assert_eq!(code(registered), Some(error_code::RUN_CHECKPOINT_LIMIT));
    }
}

// Value: protects=the daemon, not the runner, names a turn save's ceiling,
// charges a registration only the chunks it must presign, and the owner hears
// of a refused streak once; fails_when=Begin refuses the declared catalog,
// registration stops comparing the save's new bytes with the ceiling, writes a
// notice per refusal, or Commit never writes the resumed notice; why_new=the
// ceiling moved from the declared Begin to registration; seam=the production
// Begin, Objects, Abandon and Commit over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_turn_save_over_the_ceiling_is_refused_and_told_once_then_resumed() -> Checked {
    let mut case = Case::new().await?;
    case.runs = case.runs.clone().with_limits(RunLimits {
        save_ceilings: SaveCeilings {
            turn: charged(100),
            ..SaveCeilings::default()
        },
        ..RunLimits::default()
    });
    let files = Files::for_case(case).await?;
    let Response::Begun(plan) = files
        .execute(files_begin(&files.case, 10 * charged(100)).action)
        .await?
    else {
        return Err("a Begin is never refused for what it declares".into());
    };
    let checkpoint = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(plan.pin.id.clone()),
    };
    oversized_twice(&files, &checkpoint).await;
    let refusal = json!({"kind": "save_refused_for_size", "scope": "turn",
                         "new_bytes": charged(101), "ceiling_bytes": charged(100)});
    assert_eq!(
        notices(&files.case).await?,
        std::slice::from_ref(&refusal),
        "one notice per streak"
    );
    // The runner abandons a capture its registration refused.
    files
        .execute(TurnCheckpointAction::Abandon(TurnCheckpointAbandon {
            checkpoint,
        }))
        .await?;

    let store = turn_store(&files.case)?;
    let history = root(&files.case, TurnWorkspace::ApiOnly);
    publish(&files.case, &store, &history).await?;
    assert_eq!(
        notices(&files.case).await?,
        [refusal, json!({"kind": "save_resumed", "scope": "turn"})],
        "the next save that fits says so"
    );
    files.finish().await;
    Ok(())
}
