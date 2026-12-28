//! Live Postgres parity, degradation, and query-folding proofs for `assignment_context.sql`
//! and fresh vs resumed `task_source` derivation.

mod compaction;
mod degradation;
mod parity;
mod task_source;
mod unfinished_tasks;

use af_core::id::Uuid7;
use af_core::turn::status;
use af_wire::context::{CHAT_ESTIMATOR, fixed_chat_prompt};
use af_wire::run::{RunPayload, TaggedRun};
use af_wire::turn::TurnKind;
use afd_db::test_util::{TurnFacts, TurnSeed, mint_id};
use afd_turns::Producer;
use serde_json::json;

use super::chat::{Chat, Issued};
use crate::seed::ACTOR;

fn with_fleet_run<R>(answer: &serde_json::Value, check: impl FnOnce(RunPayload<'_>) -> R) -> R {
    let body = answer.to_string();
    let TaggedRun::Fleet(run) =
        serde_json::from_str::<TaggedRun<'_>>(&body).expect("fleet run payload");
    check(*run)
}

fn matching_checkpoint_json(chat: &Chat, probe: &Issued, covered: u64) -> serde_json::Value {
    let measured = serde_json::to_vec(&(
        CHAT_ESTIMATOR,
        probe.context_model.as_str(),
        probe.inference.as_ref(),
        probe.model_context_tokens,
    ))
    .expect("serialize model identity");
    json!({
        "format_version": 1,
        "identity": {
            "scope": afd_turns::context::fleet_identity(&chat.fleet),
            "model": af_core::etag::sha256_hex(&measured),
            "pinned": af_core::etag::sha256_hex(fixed_chat_prompt(&probe.fleet_name).as_bytes()),
        },
        "generation": 1,
        "covered_through": covered,
        "source_digest": "a".repeat(64),
        "summary": {
            "goal": "folded compaction summary",
            "constraints": [],
            "decisions": [],
            "completed": [],
            "remaining": [],
            "references": [],
        },
    })
}

async fn insert_tool_call_item(
    conn: &mut sqlx::PgConnection,
    chat: &Chat,
    turn_id: &Uuid7,
    tool: &str,
    at: jiff_sqlx::Timestamp,
) {
    sqlx::query(
        "INSERT INTO loops.items \
         (id, workspace_id, fleet_id, thread_id, run_id, turn_id, fencing_token, sequence, \
          kind, tool, status, arguments, truncated_arguments, output, output_line_count, \
          truncated, created_at, updated_at) \
         VALUES ($1, $2, $3, $3, NULL, $4, 1, 1, 'tool_call', $5, 'succeeded', \
                 '{\"cmd\":\"echo ok\"}'::jsonb, false, 'ok', 1, false, $6, $6)",
    )
    .bind(mint_id())
    .bind(&chat.workspace)
    .bind(&chat.fleet)
    .bind(turn_id)
    .bind(tool)
    .bind(at)
    .execute(&mut *conn)
    .await
    .expect("insert tool call item");
}

async fn seed_done_turn_with_call(
    chat: &Chat,
    message: &str,
    answer: &str,
    tool: &str,
    at: jiff::Timestamp,
) -> (Uuid7, i64) {
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let turn_id = mint_id();
    let request = json!({ "message": message }).to_string();
    TurnSeed::new(
        &chat.fleet,
        &chat.workspace,
        &turn_id,
        TurnFacts {
            actor: ACTOR,
            event_type: TurnKind::Chat.as_str(),
            status: status::PROCESSED,
        },
    )
    .request_json(&request)
    .answer_text(answer)
    .at(at)
    .insert(&mut *conn)
    .await
    .expect("insert done turn");
    let seq: i64 = sqlx::query_scalar("SELECT sequence FROM loops.done_turns WHERE id = $1")
        .bind(&turn_id)
        .fetch_one(&mut *conn)
        .await
        .expect("done turn sequence");
    insert_tool_call_item(
        &mut conn,
        chat,
        &turn_id,
        tool,
        jiff_sqlx::Timestamp::from(at),
    )
    .await;
    (turn_id, seq)
}

async fn seed_share_overlay(chat: &Chat, child_id: &str, branch: &str) {
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let body = json!({
        "message": "subagent finished",
        "share_overlay": {
            "child_lane_id": child_id,
            "role": "worker",
            "branch": branch,
            "checkpoint_id": null,
            "diff_patch": "--- a/x\n+++ b/x\n+hello\n",
        }
    });
    sqlx::query(
        "INSERT INTO loops.active_turns \
         (id, thread_id, fleet_id, workspace_id, kind, actor, status, request_json, \
          created_at, updated_at) \
         VALUES ($1, $2, $2, $3, $4, 'subagent:worker', 'queued', $5, now(), now())",
    )
    .bind(mint_id())
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(TurnKind::SubagentMsg.as_str())
    .bind(body)
    .execute(&mut *conn)
    .await
    .expect("insert share overlay row");
}

async fn seed_continuation_turn(chat: &Chat, root_turn_id: &Uuid7) -> Uuid7 {
    let cont_id = mint_id();
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO loops.active_turns \
         (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer, payload_digest, \
          request_json, resumes_turn_id, created_at, updated_at) \
         VALUES ($1, $2, $2, $3, 'continuation', 'approval:user_abc', 'queued', $4, 'digest', \
                 '{\"message\":\"approved\"}'::jsonb, $5, now(), now())",
    )
    .bind(&cont_id)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(Producer::QuestionAnswer.as_str())
    .bind(root_turn_id)
    .execute(&mut *conn)
    .await
    .expect("insert continuation");
    sqlx::query("UPDATE loops.threads SET ready_at = now(), updated_at = now() WHERE id = $1")
        .bind(&chat.fleet)
        .execute(&mut *conn)
        .await
        .expect("mark lane ready");
    cont_id
}
