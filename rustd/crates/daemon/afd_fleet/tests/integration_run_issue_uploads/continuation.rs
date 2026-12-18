//! Proves checkpointed continuations receive all fleet uploads in upload order.

use af_core::id::Uuid7;
use af_wire::run::{
    CheckpointOperationId, TurnCheckpointAction, TurnCheckpointBegin, TurnCheckpointCommand,
    TurnCheckpointCommit, TurnCheckpointRef, TurnPrivateRoot, TurnScope, TurnWorkspace,
};
use af_wire::turn::TurnKind;
use afd_db::test_util::{TurnFacts, TurnSeed, mint_id};
use afd_fleet::run::{RunService, turn_checkpoint::TurnRun};
use serde_json::json;

use super::{
    assert_upload_ids, assign_next, enqueue_chat, insert_upload_row, seed_foreign_upload,
    setup_plane,
};
use crate::seed::{self, MODEL, PROVIDER};
use crate::support::Fixtures;

fn build_cmd(fence: u64, action: TurnCheckpointAction) -> garde::Valid<TurnCheckpointCommand> {
    garde::Unvalidated::new(TurnCheckpointCommand {
        fencing_token: fence,
        operation_id: CheckpointOperationId(mint_id().as_str().to_owned()),
        action,
    })
    .validate()
    .expect("checkpoint command")
}

fn begin_action(history: &str) -> TurnCheckpointAction {
    TurnCheckpointAction::Begin(TurnCheckpointBegin {
        expected_head: None,
        parent: None,
        format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
        workspace: TurnWorkspace::ApiOnly,
        history_digest: af_core::etag::sha256_hex(history.as_bytes()),
        page_count: 0,
        new_bytes: 0,
        logical_bytes: 0,
        entry_count: 0,
    })
}

fn sample_history(ids: (&Uuid7, &Uuid7, &Uuid7)) -> String {
    let scope = TurnScope {
        workspace_id: CheckpointOperationId(ids.0.as_str().to_owned()),
        fleet_id: CheckpointOperationId(ids.1.as_str().to_owned()),
        turn_id: CheckpointOperationId(ids.2.as_str().to_owned()),
        workspace: TurnWorkspace::ApiOnly,
    };
    json!({
        "format": af_wire::run::TURN_CHECKPOINT_FORMAT, "scope": scope, "model": MODEL,
        "provider": PROVIDER, "root": {"messages": [{"User": "hi"}],
        "driver": {"answers": ["hi"], "completed_steps": 1},
        "memory": {"pending": [], "superseded": [], "misses": 0}, "pinned": 0, "folds": [],
        "task_source": {"turn_id": scope.turn_id, "bytes": 2}}
    })
    .to_string()
}

async fn publish_api_checkpoint(
    plane: &RunService,
    runner: &Uuid7,
    run_id: &Uuid7,
    fence: u64,
    ids: (&Uuid7, &Uuid7, &Uuid7),
) {
    let run = TurnRun {
        runner_id: runner,
        run_id,
        fencing_token: fence,
    };
    let history = sample_history(ids);
    let begin = build_cmd(fence, begin_action(&history));
    let cipher = af_wire::durable_task::CheckpointCipher::default();
    let plan = plane
        .runs
        .begin_turn_checkpoint(run, &begin, cipher)
        .await
        .expect("begin");
    let manifest_root =
        af_crypto::checkpoint_digest::manifest_root(std::iter::empty::<(&str, &str)>());
    let commit = build_cmd(
        fence,
        TurnCheckpointAction::Commit(TurnCheckpointCommit {
            checkpoint: TurnCheckpointRef {
                checkpoint_id: plan.checkpoint_id,
                pin_id: CheckpointOperationId(plan.pin.id),
            },
            root: TurnPrivateRoot { history },
            manifest_root,
            folds: Vec::new(),
            uploaded: Vec::new(),
        }),
    );
    plane
        .turn_checkpoints
        .execute(&plane.runs, run, &commit)
        .await
        .expect("commit");
}

async fn insert_resuming_continuation(
    conn: &mut sqlx::PgConnection,
    fleet: &Uuid7,
    workspace: &Uuid7,
    chat_turn: &Uuid7,
) {
    let cont_id = mint_id();
    let ins = "INSERT INTO loops.active_turns (id, thread_id, fleet_id, workspace_id, kind, \
               actor, status, producer, producer_key, payload_digest, request_json, \
               resumes_turn_id, created_at, updated_at) VALUES ($1, $2, $2, $3, 'continuation', \
               'continuation', 'queued', 'question_answer', $4, '00', '{}', $5, now(), now())";
    sqlx::query(ins)
        .bind(&cont_id)
        .bind(fleet)
        .bind(workspace)
        .bind(cont_id.as_str())
        .bind(chat_turn)
        .execute(conn)
        .await
        .expect("insert continuation");
}

async fn enqueue_resuming_continuation(
    fixtures: &Fixtures,
    fleet: &Uuid7,
    workspace: &Uuid7,
    run_id: &Uuid7,
    chat_turn: &Uuid7,
) {
    let mut conn = fixtures.database.acquire().await.expect("db");
    for (sql, id) in [
        (
            "UPDATE loops.runs SET status = 'completed' WHERE id = $1",
            run_id,
        ),
        ("DELETE FROM loops.active_turns WHERE id = $1", chat_turn),
        (
            "UPDATE loops.threads SET status = 'idle', active_run_id = NULL, run_expires_at = now() - interval '1 second', ready_at = now() WHERE id = $1",
            fleet,
        ),
    ] {
        sqlx::query(sql)
            .bind(id)
            .execute(&mut *conn)
            .await
            .expect("update state");
    }
    let kind = TurnFacts {
        actor: seed::ACTOR,
        event_type: TurnKind::Chat.as_str(),
        status: af_core::turn::status::PROCESSED,
    };
    TurnSeed::new(fleet, workspace, chat_turn, kind)
        .request_json("{}")
        .at(fixtures.enrolled_at())
        .insert(&mut *conn)
        .await
        .expect("archive chat turn");
    insert_resuming_continuation(&mut conn, fleet, workspace, chat_turn).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_checkpointed_continuation_receives_all_fleet_uploads_in_order() {
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, tenant, [runner]) = seed::seeded_parts::<1>(&fixtures).await;
    let _foreign = seed_foreign_upload(&fixtures, &workspace, &tenant).await;
    let first = insert_upload_row(&fixtures, &workspace, &fleet, "a.pdf").await;
    let second = insert_upload_row(&fixtures, &workspace, &fleet, "b.pdf").await;
    let (_default, mut plane) = setup_plane(&fixtures, &workspace, &tenant).await;
    plane.runs = plane.runs.with_checkpoint_resume(true);
    let chat_turn = enqueue_chat(
        &fixtures,
        &fleet,
        &workspace,
        json!({"message":"start","uploads":[first.as_str()]}),
    )
    .await;
    let (fence, assigned) = assign_next(&fixtures, &plane, &runner, &fleet).await;
    let run_id = Uuid7::parse(
        assigned
            .get("run_id")
            .and_then(serde_json::Value::as_str)
            .expect("run_id"),
    )
    .expect("uuid");
    publish_api_checkpoint(
        &plane,
        &runner,
        &run_id,
        fence,
        (&workspace, &fleet, &chat_turn),
    )
    .await;
    enqueue_resuming_continuation(&fixtures, &fleet, &workspace, &run_id, &chat_turn).await;
    let (_, cont_body) = assign_next(&fixtures, &plane, &runner, &fleet).await;
    assert!(cont_body.get("turn_resume").is_some_and(|v| !v.is_null()));
    let mut expected = [first, second];
    expected.sort();
    assert_upload_ids(&cont_body, &[&expected[0], &expected[1]]);
    fixtures.cleanup().await;
}
