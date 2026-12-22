//! API-only publication needs encrypted PostgreSQL state and no file-storage backend.

use af_core::id::Uuid7;
use af_wire::run::{
    CheckpointOperationId, TurnCheckpointAction, TurnCheckpointAdopt, TurnCheckpointCommand,
    TurnCheckpointCommit, TurnCheckpointPinRelease, TurnCheckpointRead, TurnCheckpointRef,
    TurnCheckpointResponse, TurnPrivateRoot, TurnResume, TurnScope, TurnWorkspace,
};
use afd_fleet::run::turn_checkpoint::TurnCheckpoints;
use serde_json::json;

use super::{Case, Checked, valid};

pub(super) fn root(case: &Case, workspace: TurnWorkspace) -> TurnPrivateRoot {
    let scope = TurnScope {
        workspace_id: CheckpointOperationId(case.acquired.workspace_id.as_str().to_owned()),
        fleet_id: CheckpointOperationId(case.acquired.fleet_id.as_str().to_owned()),
        turn_id: CheckpointOperationId(case.acquired.turn_id.as_str().to_owned()),
        workspace,
    };
    TurnPrivateRoot {
        history: json!({"format":af_wire::run::TURN_CHECKPOINT_FORMAT,"scope":scope,"model":crate::seed::MODEL,
        "provider":crate::seed::PROVIDER,"root":{"messages":[{"User":"accepted-prefix"}],
        "driver":{"answers":["accepted-prefix"],"completed_steps":1},
        "memory":{"pending":[],"superseded":[],"misses":0},"pinned":0,"folds":[],
        "task_source":{"turn_id":scope.turn_id,"bytes":"accepted-prefix".len()}}})
        .to_string(),
    }
}

pub(super) fn command(case: &Case, action: TurnCheckpointAction) -> TurnCheckpointCommand {
    TurnCheckpointCommand {
        fencing_token: case.acquired.fence.as_u64(),
        operation_id: CheckpointOperationId(afd_db::test_util::mint_id().as_str().to_owned()),
        action,
    }
}

pub(super) async fn publish(
    case: &Case,
    store: &TurnCheckpoints,
    root: &TurnPrivateRoot,
) -> Checked<Box<TurnResume>> {
    let mut begin = case.command();
    if let TurnCheckpointAction::Begin(input) = &mut begin.action {
        input.history_digest = af_core::etag::sha256_hex(root.history.as_bytes());
    }
    let plan = case.begin(begin).await?;
    let checkpoint = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(plan.pin.id.clone()),
    };
    let commit = valid(command(
        case,
        TurnCheckpointAction::Commit(TurnCheckpointCommit {
            checkpoint,
            root: root.clone(),
            manifest_root: af_crypto::checkpoint_digest::manifest_root(std::iter::empty::<(
                &str,
                &str,
            )>()),
            folds: Vec::new(),
            uploaded: Vec::new(),
        }),
    ))?;
    let TurnCheckpointResponse::Committed(descriptor) =
        store.execute(&case.runs, case.run(), &commit).await?
    else {
        return Err("publication must acknowledge a committed generation".into());
    };
    let TurnCheckpointResponse::Committed(replay) =
        store.execute(&case.runs, case.run(), &commit).await?
    else {
        return Err("lost acknowledgement must return the same committed generation".into());
    };
    assert_eq!(replay, descriptor);
    Ok(descriptor)
}

async fn assert_sealed(case: &Case, root: &TurnPrivateRoot, descriptor: &TurnResume) -> Checked {
    let mut connection = case.fixtures.database.acquire().await?;
    let (head, ready, sealed): (Uuid7, bool, Vec<u8>) = sqlx::query_as(
        "SELECT h.head_checkpoint_id,p.ready_at IS NOT NULL,p.root_sealed
        FROM runner.checkpoint_heads h JOIN runner.checkpoints p ON p.id=h.head_checkpoint_id WHERE h.turn_id=$1",
    )
    .bind(&case.acquired.turn_id)
    .fetch_one(&mut *connection)
    .await?;
    assert_eq!(head.as_str(), descriptor.checkpoint_id.0);
    assert!(ready);
    assert_ne!(sealed.as_slice(), root.history.as_bytes());
    Ok(())
}

async fn read_and_adopt(
    case: &Case,
    store: &TurnCheckpoints,
    root: &TurnPrivateRoot,
    descriptor: &TurnResume,
) -> Checked {
    let read = valid(command(
        case,
        TurnCheckpointAction::Read(TurnCheckpointRead {
            descriptor: Box::new(descriptor.clone()),
        }),
    ))?;
    let TurnCheckpointResponse::Read(saved) = store.execute(&case.runs, case.run(), &read).await?
    else {
        return Err("reader must return the exact committed root".into());
    };
    assert_eq!(saved.descriptor, *descriptor);
    assert_eq!(saved.root.history, root.history);
    assert_eq!(saved.folds, Vec::new());
    let reference = TurnCheckpointRef {
        checkpoint_id: descriptor.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(saved.pin.id),
    };
    let adopt = valid(command(
        case,
        TurnCheckpointAction::Adopt(TurnCheckpointAdopt {
            checkpoint: reference.clone(),
        }),
    ))?;
    assert!(
        matches!(store.execute(&case.runs, case.run(), &adopt).await?, TurnCheckpointResponse::Adopted(covered) if covered.is_empty())
    );
    release_and_refuse_replayed_read(case, store, reference, read).await
}

async fn release_and_refuse_replayed_read(
    case: &Case,
    store: &TurnCheckpoints,
    reference: TurnCheckpointRef,
    read: garde::Valid<TurnCheckpointCommand>,
) -> Checked {
    let release = valid(command(
        case,
        TurnCheckpointAction::PinRelease(TurnCheckpointPinRelease {
            checkpoint: reference,
        }),
    ))?;
    assert!(matches!(
        store.execute(&case.runs, case.run(), &release).await?,
        TurnCheckpointResponse::PinReleased
    ));
    assert!(
        store
            .execute(&case.runs, case.run(), &read)
            .await
            .is_err_and(|fault| fault.code() == af_core::error_code::RUN_CHECKPOINT_CONFLICT)
    );
    Ok(())
}

#[tokio::test]
async fn api_only_publication_is_sealed_atomic_replayable_and_readable_without_file_storage()
-> Checked {
    let case = Case::new().await?;
    let root = root(&case, TurnWorkspace::ApiOnly);
    let store = super::turn_store(&case)?;
    let descriptor = publish(&case, &store, &root).await?;
    assert_sealed(&case, &root, &descriptor).await?;
    read_and_adopt(&case, &store, &root, &descriptor).await
}

#[tokio::test]
async fn runner_private_root_with_stopped_daemons_round_trips_through_live_checkpoint_store()
-> Checked {
    let case = Case::new().await?;
    let scope = TurnScope {
        workspace_id: CheckpointOperationId(case.acquired.workspace_id.as_str().to_owned()),
        fleet_id: CheckpointOperationId(case.acquired.fleet_id.as_str().to_owned()),
        turn_id: CheckpointOperationId(case.acquired.turn_id.as_str().to_owned()),
        workspace: TurnWorkspace::ApiOnly,
    };
    let long_command = format!("python3 -m http.server --comment {}", "x".repeat(5_000));
    let private_root = TurnPrivateRoot {
        history: json!({
            "format": af_wire::run::TURN_CHECKPOINT_FORMAT,
            "scope": scope,
            "model": crate::seed::MODEL,
            "provider": crate::seed::PROVIDER,
            "root": {
                "messages": [{"User": "launch daemon"}],
                "stopped_daemons": [{"id": "bg-1", "command": long_command}],
                "future_runner_field": {"v": 1},
                "folds": [],
                "task_source": {"turn_id": scope.turn_id, "bytes": 13}
            }
        })
        .to_string(),
    };
    let store = super::turn_store(&case)?;
    let descriptor = publish(&case, &store, &private_root).await?;
    assert_sealed(&case, &private_root, &descriptor).await?;
    read_and_adopt(&case, &store, &private_root, &descriptor).await?;
    case.fixtures.cleanup().await;
    Ok(())
}
