//! File checkpoints adopt the exact saved input prefix before any replacement work.

use super::{
    Checked,
    expiry::release_after_expiry,
    publication::{command, root},
    storage::Files,
    valid,
};
use af_core::id::Uuid7;
use af_wire::run::{
    CheckpointOperationId, FoldRef, TurnCheckpointAction as Action, TurnCheckpointAdopt,
    TurnCheckpointBegin, TurnCheckpointCommit, TurnCheckpointPageWrite, TurnCheckpointPinRelease,
    TurnCheckpointRead, TurnCheckpointRef, TurnCheckpointResponse as Response, TurnResume,
    TurnWorkspace,
};
use sqlx::Connection as _;

const MESSAGE: &str = "Use staging before publishing";

#[tokio::test]
async fn file_recovery_adopts_the_saved_nonempty_prefix_under_the_replacement_fence() -> Checked {
    let mut files = Files::new().await?;
    let (saved, fold) = publish(&files).await?;
    let previous = files.case.issued.run_id.clone();
    files.case.replace().await?;
    let reference = read(&files, saved).await?;
    let Response::Adopted(covered) = files
        .execute(Action::Adopt(TurnCheckpointAdopt {
            checkpoint: reference.clone(),
        }))
        .await?
    else {
        return Err("adopted exact prefix".into());
    };
    assert_eq!(covered, vec![fold.clone()]);
    let assign = assignment(&files, &fold).await?;
    assert_ne!(assign.owner, previous);
    assert_eq!(assign.owner, files.case.issued.run_id);
    assert_eq!(assign.fence, files.case.acquired.fence.as_i64());
    assert!(!assign.settled);
    assert!(matches!(
        files
            .execute(Action::PinRelease(TurnCheckpointPinRelease {
                checkpoint: reference
            }))
            .await?,
        Response::PinReleased
    ));
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn reader_expiry_during_a_fold_lock_wait_rolls_back_every_adopted_assignment() -> Checked {
    let mut files = Files::new().await?;
    let (saved, fold) = publish(&files).await?;
    let previous = files.case.issued.run_id.clone();
    files.case.replace().await?;
    let reference = read(&files, saved).await?;
    let mut connection = files.case.fixtures.database.acquire().await?;
    let deadline: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "UPDATE runner.checkpoint_pins SET expires_at=clock_timestamp()+interval '1400 milliseconds' WHERE id=$1 RETURNING expires_at",
    ).bind(Uuid7::parse(&reference.pin_id.0)?).fetch_one(&mut *connection).await?;
    let mut held = connection.begin().await?;
    let controller: i32 = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM loops.active_turns WHERE id=$1 FOR UPDATE",
    )
    .bind(Uuid7::parse(&fold.turn_id.0)?)
    .fetch_one(&mut *held)
    .await?;
    let (result, released) = tokio::join!(
        files.execute(Action::Adopt(TurnCheckpointAdopt {
            checkpoint: reference
        })),
        release_after_expiry(&files, held, controller, deadline.to_jiff())
    );
    released?;
    assert!(result.is_err_and(|failure| {
        failure
            .downcast_ref::<afd_fleet::Error>()
            .is_some_and(|failure| failure.code() == af_core::error_code::RUN_CHECKPOINT_CONFLICT)
    }));
    assert_eq!(assignment(&files, &fold).await?.owner, previous);
    drop(connection);
    files.finish().await;
    Ok(())
}

async fn publish(files: &Files) -> Checked<(Box<TurnResume>, FoldRef)> {
    let fold = incorporate(files).await?;
    let Response::Committed(saved) = commit_covering(files, &fold).await? else {
        return Err("saved complete file generation".into());
    };
    Ok((saved, fold))
}

/// A one-page file capture whose root and Commit both cover `fold`.
async fn commit_covering(files: &Files, fold: &FoldRef) -> Checked<Response> {
    let workspace = TurnWorkspace::Files {
        toolbox_digest: "a".repeat(64),
        sandbox: super::sandbox(),
    };
    let history = history(files, workspace.clone(), fold)?;
    let Response::Begun(plan) = files
        .execute(Action::Begin(TurnCheckpointBegin {
            expected_head: None,
            parent: None,
            format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
            workspace,
            history_digest: af_core::etag::sha256_hex(history.history.as_bytes()),
            page_count: 1,
            new_bytes: 0,
            logical_bytes: 0,
            entry_count: 0,
        }))
        .await?
    else {
        return Err("file plan".into());
    };
    let reference = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id,
        pin_id: CheckpointOperationId(plan.pin.id),
    };
    let manifest = empty_manifest(files, &reference, &plan.page_ids).await?;
    files
        .execute(Action::Commit(TurnCheckpointCommit {
            checkpoint: reference,
            root: history,
            manifest_root: manifest,
            folds: vec![fold.clone()],
            uploaded: Vec::new(),
        }))
        .await
}

// Value: protects=a generation covers only inputs folded into the run at the
// positions they hold; fails_when=commit stops comparing each covered input
// with its locked row; why_new=a mismatched fold had no case; seam=the
// production fold assignment, then a Commit claiming that input one position
// later.
#[tokio::test]
async fn a_commit_covering_an_input_at_another_position_conflicts() -> Checked {
    let files = Files::new().await?;
    let fold = incorporate(&files).await?;
    let claimed = FoldRef {
        sequence: fold.sequence + 1,
        ..fold
    };
    let refused = commit_covering(&files, &claimed).await;
    assert!(refused.is_err_and(|failure| {
        failure
            .downcast_ref::<afd_fleet::Error>()
            .is_some_and(|failure| failure.code() == af_core::error_code::RUN_CHECKPOINT_CONFLICT)
    }));
    assert_eq!(files.case.counts().await?.3, None);
    files.finish().await;
    Ok(())
}

async fn empty_manifest(
    files: &Files,
    reference: &TurnCheckpointRef,
    page_ids: &[CheckpointOperationId],
) -> Checked<String> {
    let page_id = page_ids.first().ok_or("page")?.clone();
    let page = af_wire::durable_task::CheckpointPage {
        page_number: 0,
        entries: Vec::new(),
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
    Ok(af_crypto::checkpoint_digest::manifest_root([(
        page_id.0.as_str(),
        digest.as_str(),
    )]))
}

fn history(
    files: &Files,
    workspace: TurnWorkspace,
    fold: &FoldRef,
) -> Checked<af_wire::run::TurnPrivateRoot> {
    let mut history = root(&files.case, workspace);
    let mut encoded: serde_json::Value = serde_json::from_str(&history.history)?;
    *encoded.pointer_mut("/root/folds").ok_or("root folds")? = serde_json::to_value([&fold])?;
    *encoded
        .pointer_mut("/root/task_source")
        .ok_or("root task source")? = serde_json::to_value(af_wire::run::TaskSource {
        turn_id: fold.turn_id.0.clone(),
        bytes: MESSAGE.len(),
    })?;
    encoded
        .pointer_mut("/root/messages")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("root messages")?
        .push(serde_json::json!({"User": MESSAGE}));
    history.history = serde_json::to_string(&encoded)?;
    Ok(history)
}

async fn incorporate(files: &Files) -> Checked<FoldRef> {
    let turns = afd_turns::Turns::new(
        files.case.fixtures.database.clone(),
        files.case.fixtures.bus().clone(),
        af_crypto::entropy::Entropy::new(),
    );
    let body = serde_json::json!({"message": MESSAGE}).to_string();
    let actor = afd_turns::view::steer_actor("checkpoint-owner");
    let admitted = turns
        .admit(afd_turns::IncomingTurn {
            producer: afd_turns::Producer::Steer,
            key: afd_turns::Key::Unrepeatable,
            fleet: &files.case.acquired.fleet_id,
            workspace: &files.case.acquired.workspace_id,
            actor: &actor,
            event_type: af_wire::turn::TurnKind::Chat,
            request_json: &body,
            reply: afd_turns::Reply::None,
            sender_id: None,
        })
        .await?;
    let assigned = files
        .case
        .runs
        .assign_folds(
            &files.case.runner,
            &files.case.issued.run_id,
            files.case.acquired.fence.as_u64(),
            0,
        )
        .await?;
    let input = assigned.inputs.first().ok_or("incorporated follow-up")?;
    assert_eq!(assigned.inputs.len(), 1);
    assert_eq!(input.turn_id, admitted.stored.id.as_str());
    Ok(FoldRef {
        turn_id: CheckpointOperationId(input.turn_id.to_string()),
        sequence: input.sequence,
    })
}

async fn read(files: &Files, saved: Box<TurnResume>) -> Checked<TurnCheckpointRef> {
    let request = valid(command(
        &files.case,
        Action::Read(TurnCheckpointRead { descriptor: saved }),
    ))?;
    let Response::Read(read) = files
        .store
        .execute(&files.case.runs, files.case.run(), &request)
        .await?
    else {
        return Err("complete pinned root".into());
    };
    assert!(read.root.history.contains(MESSAGE));
    assert_eq!(read.folds.len(), 1);
    Ok(TurnCheckpointRef {
        checkpoint_id: read.descriptor.checkpoint_id,
        pin_id: CheckpointOperationId(read.pin.id),
    })
}

#[derive(sqlx::FromRow)]
struct Assignment {
    owner: Uuid7,
    fence: i64,
    settled: bool,
}

async fn assignment(files: &Files, fold: &FoldRef) -> Checked<Assignment> {
    let mut connection = files.case.fixtures.database.acquire().await?;
    Ok(sqlx::query_as(
        "SELECT input_run_id AS owner, input_fence AS fence, false AS settled FROM loops.active_turns WHERE id=$1
         UNION ALL
         SELECT input_run_id AS owner, input_fence AS fence, true AS settled FROM loops.done_turns WHERE id=$1",
    )
        .bind(Uuid7::parse(&fold.turn_id.0)?).fetch_one(&mut *connection).await?)
}

// Value: protects=an active durable-task row sitting between the run's head and
// a folded steer does not trigger RUN_CHECKPOINT_CONFLICT (UZ-RUN-029);
// fails_when=validate_folds.sql omits the durable_task_id/generation filter that
// assign_inputs.sql applies; why_new=prior fold tests had no interleaved
// durable-task row; seam=TurnCheckpointCommit and Adopt over live Postgres.
#[tokio::test]
async fn commit_with_folded_input_ignores_interleaved_durable_task_rows() -> Checked {
    let mut files = Files::new().await?;
    let dt_turn = afd_db::test_util::mint_id();
    let dt_id = afd_db::test_util::mint_id();
    let item_id = afd_db::test_util::mint_id();
    let mut connection = files.case.fixtures.database.acquire().await?;
    let mut tx = connection.begin().await?;
    sqlx::query("SET CONSTRAINTS ALL DEFERRED")
        .execute(&mut *tx)
        .await?;
    let tenant_id: Uuid7 = sqlx::query_scalar("SELECT tenant_id FROM fleet.fleets WHERE id = $1")
        .bind(&files.case.acquired.fleet_id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO loops.threads \
           (id, fleet_id, workspace_id, tenant_id, thread_type, status, fencing_token, \
            run_expires_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'task', 'active', 1, now() + interval '5 minutes', now(), now())",
    )
    .bind(&dt_id)
    .bind(&files.case.acquired.fleet_id)
    .bind(&files.case.acquired.workspace_id)
    .bind(&tenant_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO fleet.task_items \
           (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, \
            action, durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 0, 'digest', 'create', $6, now(), now())",
    )
    .bind(&item_id)
    .bind(&files.case.acquired.fleet_id)
    .bind(&files.case.acquired.workspace_id)
    .bind(&files.case.acquired.turn_id)
    .bind(afd_db::test_util::mint_id())
    .bind(&dt_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO fleet.tasks \
           (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, title, objective, \
            questions, goal_hash, target, status, resource_version, generation, stop_generation, \
            input_sequence, covered_input_sequence, commit_sequence, confirmed_commit_sequence, \
            used_model_nanos, used_running_nanos, used_runs, used_commits, used_decision_calls, \
            created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 'Fold filter check', 'Ignore durable task row', '[]'::jsonb, 'hash', \
                 '{}'::jsonb, 'running', 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, now(), now())",
    )
    .bind(&dt_id)
    .bind(&files.case.acquired.fleet_id)
    .bind(&files.case.acquired.workspace_id)
    .bind(&tenant_id)
    .bind(&item_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO loops.active_turns (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer, \
           producer_key, payload_digest, request_json, durable_task_id, durable_task_generation, created_at, updated_at) \
         SELECT $1, thread_id, fleet_id, workspace_id, $2, actor, status, $3, $4, payload_digest, \
           request_json, $5, 1, created_at, updated_at \
         FROM loops.active_turns WHERE id = $6",
    )
    .bind(&dt_turn)
    .bind(af_wire::turn::TurnKind::Continuation.as_str())
    .bind(afd_turns::Producer::DurableTaskContinuation.as_str())
    .bind(afd_db::test_util::mint_id().as_str().to_owned())
    .bind(&dt_id)
    .bind(&files.case.acquired.turn_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    drop(connection);

    let (saved, fold) = publish(&files).await?;
    files.case.replace().await?;
    let reference = read(&files, saved).await?;
    let Response::Adopted(covered) = files
        .execute(Action::Adopt(TurnCheckpointAdopt {
            checkpoint: reference.clone(),
        }))
        .await?
    else {
        return Err("adopted exact prefix".into());
    };
    assert_eq!(covered, vec![fold]);
    files
        .execute(Action::PinRelease(TurnCheckpointPinRelease {
            checkpoint: reference,
        }))
        .await?;
    files.finish().await;
    Ok(())
}

// Value: protects=a QuestionAnswer turn that folds a follow-up steer commits
// without conflicting on the answer turn row itself; fails_when=folds::validate
// binds root_asking_turn instead of the run's own turn_id; why_new=prior fold
// tests ran only on root chat turns; seam=TurnCheckpointCommit over live Postgres.
#[tokio::test]
async fn question_answer_commit_with_folded_steer_succeeds() -> Checked {
    let files = Files::new().await?;
    let answer_id = afd_db::test_util::mint_id();
    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query(
        "INSERT INTO loops.active_turns (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer, \
           producer_key, payload_digest, request_json, resumes_turn_id, run_fence, created_at, updated_at) \
         SELECT $1, thread_id, fleet_id, workspace_id, $2, actor, status, $3, $4, payload_digest, \
           request_json, id, run_fence, created_at, updated_at \
         FROM loops.active_turns WHERE id = $5",
    )
    .bind(&answer_id)
    .bind(af_wire::turn::TurnKind::Continuation.as_str())
    .bind(afd_turns::Producer::QuestionAnswer.as_str())
    .bind(afd_db::test_util::mint_id().as_str().to_owned())
    .bind(&files.case.acquired.turn_id)
    .execute(&mut *connection)
    .await?;
    sqlx::query("UPDATE loops.runs SET turn_id = $2 WHERE id = $1")
        .bind(&files.case.issued.run_id)
        .bind(&answer_id)
        .execute(&mut *connection)
        .await?;
    drop(connection);

    let (_saved, _fold) = publish(&files).await?;
    files.finish().await;
    Ok(())
}

// Value: protects=a nonempty prefix folded before asking a question remains
// readable and restorable after a QuestionAnswer turn replaces the run;
// fails_when=validate_folds.sql starts its lower bound at run_turn_id instead of
// root_asking_turn; why_new=prior answer fold test folded only after the answer;
// seam=publish before answer, then Read/Adopt under the QuestionAnswer turn.
#[tokio::test]
async fn question_answer_restores_nonempty_prefix_folded_before_asking() -> Checked {
    let files = Files::new().await?;
    let (saved, fold) = publish(&files).await?;
    let answer_id = afd_db::test_util::mint_id();
    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query(
        "INSERT INTO loops.active_turns (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer, \
           producer_key, payload_digest, request_json, resumes_turn_id, root_turn_id, run_fence, created_at, updated_at) \
         SELECT $1, thread_id, fleet_id, workspace_id, $2, actor, status, $3, $4, payload_digest, \
           request_json, id, id, run_fence, created_at, updated_at \
         FROM loops.active_turns WHERE id = $5",
    )
    .bind(&answer_id)
    .bind(af_wire::turn::TurnKind::Continuation.as_str())
    .bind(afd_turns::Producer::QuestionAnswer.as_str())
    .bind(afd_db::test_util::mint_id().as_str().to_owned())
    .bind(&files.case.acquired.turn_id)
    .execute(&mut *connection)
    .await?;
    sqlx::query("UPDATE loops.runs SET turn_id = $2 WHERE id = $1")
        .bind(&files.case.issued.run_id)
        .bind(&answer_id)
        .execute(&mut *connection)
        .await?;
    drop(connection);

    let reference = read(&files, saved).await?;
    let Response::Adopted(covered) = files
        .execute(Action::Adopt(TurnCheckpointAdopt {
            checkpoint: reference.clone(),
        }))
        .await?
    else {
        return Err("adopted pre-question prefix".into());
    };
    assert_eq!(covered, vec![fold]);
    files
        .execute(Action::PinRelease(TurnCheckpointPinRelease {
            checkpoint: reference,
        }))
        .await?;
    files.finish().await;
    Ok(())
}
