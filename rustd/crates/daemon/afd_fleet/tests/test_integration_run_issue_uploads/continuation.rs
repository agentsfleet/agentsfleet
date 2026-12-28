//! Proves checkpointed continuations receive all fleet uploads in upload order.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use af_wire::run::{
    CheckpointOperationId, TurnCheckpointAction, TurnCheckpointBegin, TurnCheckpointCommand,
    TurnCheckpointCommit, TurnCheckpointRef, TurnPrivateRoot, TurnScope, TurnWorkspace,
};
use af_wire::turn::TurnKind;
use afd_approval::{Decision, Inbox, Resolution};
use afd_db::test_util::{TurnFacts, TurnSeed, mint_id};
use afd_fleet::run::{RunService, turn_checkpoint::TurnRun};
use afd_turns::Turns;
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
        "memory": {"pending": [], "superseded": []}, "pinned": 0, "folds": [],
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

fn waiting_question<'a>(run: &'a Uuid7, turn: &'a Uuid7, fence: u64) -> ReportRequest<'a> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: None,
        run_id: Cow::Borrowed(run.as_str()),
        turn_id: Cow::Borrowed(turn.as_str()),
        fencing_token: fence,
        outcome: Outcome::Waiting,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("Need clarification?"),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 10,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(turn.as_str()),
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
        share_overlay: None,
    }
}

async fn answer_waiting_question(fixtures: &Fixtures, fleet: &Uuid7, turn: &Uuid7) {
    let action: String = sqlx::query_scalar(
        "SELECT action_id::text FROM fleet.approvals WHERE turn_id = $1 AND approval_type = $2",
    )
    .bind(turn)
    .bind(afd_api_wire::approval::GATE_TYPE_QUESTION)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("db"))
    .await
    .expect("question approval");
    let turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let resolved = Inbox::new(fixtures.database.clone(), fixtures.bus().clone(), turns)
        .resolve(
            &action,
            Decision::Answered,
            "fixture:person",
            "Proceed",
            Some(fleet.as_str()),
        )
        .await
        .expect("resolve");
    assert!(matches!(resolved, Resolution::Resolved(_)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_non_checkpointed_continuation_hydrates_its_resumed_chat_turn_uploads() {
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, tenant, [runner]) = seed::seeded_parts::<1>(&fixtures).await;
    let upload = insert_upload_row(&fixtures, &workspace, &fleet, "resume.pdf").await;
    let (_default, plane) = setup_plane(&fixtures, &workspace, &tenant).await;
    let req_json = json!({"message":"start","uploads":[upload.as_str()]});
    let chat_turn = enqueue_chat(&fixtures, &fleet, &workspace, req_json).await;
    let (fence, assigned) = assign_next(&fixtures, &plane, &runner, &fleet).await;
    let run_id = Uuid7::parse(
        assigned
            .get("run_id")
            .and_then(serde_json::Value::as_str)
            .expect("run_id"),
    )
    .expect("uuid");
    let report = waiting_question(&run_id, &chat_turn, fence);
    let now = fixtures.metered_since(&fleet).await;
    Box::pin(plane.report_with(
        &runner,
        &report,
        now,
        None,
        &mut af_observability::verb_span::VerbClock::untimed(),
    ))
    .await
    .expect("waiting report");
    answer_waiting_question(&fixtures, &fleet, &chat_turn).await;
    let (_, cont_body) = assign_next(&fixtures, &plane, &runner, &fleet).await;
    assert_eq!(
        cont_body
            .pointer("/history/0/uploads/0/id")
            .and_then(serde_json::Value::as_str),
        Some(upload.as_str())
    );
    assert_eq!(
        cont_body
            .pointer("/history/0/uploads/0/name")
            .and_then(serde_json::Value::as_str),
        Some("resume.pdf")
    );
    fixtures.cleanup().await;
}
