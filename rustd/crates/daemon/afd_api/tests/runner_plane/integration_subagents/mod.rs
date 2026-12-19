//! Fenced runner subagent HTTP routes (`/v1/runners/me/runs/{run_id}/subagent*`)
//! and tenant fleet subagent listing: `operation_id` idempotency, idle child
//! wakeup, stale fence refusal, foreign workspace isolation, duplicate role
//! refusal, privilege/model intersection, and message metrics.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod kills;
mod seed;

use af_core::{clock, error_code, id::Uuid7};
use af_observability::test_util::Capture as MetricsCapture;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TestDatabase, mint_id};
use afd_fleet::run::Billed;
use http::{Method, StatusCode};
use serde_json::{Value, json};

pub(crate) use self::seed::seed_run;
use self::seed::{SubagentSeed, count_child_lanes};
use crate::harness::{Fleet, code_of, json_body, send};

pub(super) async fn seed_run_for_timers(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    now: jiff::Timestamp,
) -> (Uuid7, u64, String) {
    let seeded = seed_run(database, cleanup, now).await;
    (seeded.run_id, seeded.fence, seeded.token)
}

async fn verify_define_role_idempotency_and_duplicate(router: &axum::Router, seed: &SubagentSeed) {
    let roles_path = format!("/v1/runners/me/runs/{}/subagent_roles", seed.run_id);
    let body = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 1,
        "name": "auditor",
        "description": "Read-only code auditor",
        "system_prompt": "Inspect files without mutating them.",
        "write_tools": false,
        "mcp_tools": false,
        "subagent_tools": false
    })
    .to_string();
    let first = send(router, Method::POST, &roles_path, Some(&seed.token), &body).await;
    assert_eq!(first.status(), StatusCode::CREATED);
    let first_json: Value = json_body(first).await;
    let replay = send(router, Method::POST, &roles_path, Some(&seed.token), &body).await;
    assert_eq!(replay.status(), StatusCode::CREATED);
    assert_eq!(json_body(replay).await, first_json);

    let dup_body = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 2,
        "name": "auditor",
        "description": "Duplicate role name",
        "system_prompt": "Should refuse with UZ-SUBAGENT-002."
    })
    .to_string();
    let dup = send(
        router,
        Method::POST,
        &roles_path,
        Some(&seed.token),
        &dup_body,
    )
    .await;
    assert_eq!(dup.status(), StatusCode::CONFLICT);
    assert_eq!(
        code_of(dup).await,
        error_code::SUBAGENT_ROLE_EXISTS.as_str()
    );
}

async fn verify_invoke_idempotency_and_model_refusal(
    router: &axum::Router,
    database: &afd_db::Db,
    seed: &SubagentSeed,
) -> Uuid7 {
    let path = format!("/v1/runners/me/runs/{}/subagents", seed.run_id);
    let body = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 3,
        "type_name": "auditor",
        "role": "Read-Only Auditor",
        "prompt": "Inspect auth module",
        "workspace": "inherit"
    })
    .to_string();
    let first = send(router, Method::POST, &path, Some(&seed.token), &body).await;
    assert_eq!(first.status(), StatusCode::CREATED);
    let first_json: Value = json_body(first).await;
    let replay = send(router, Method::POST, &path, Some(&seed.token), &body).await;
    assert_eq!(replay.status(), StatusCode::CREATED);
    assert_eq!(json_body(replay).await, first_json);
    assert_eq!(count_child_lanes(database, &seed.fleet).await, 1);

    let bad_model = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 4,
        "type_name": "research",
        "role": "Escalated Model",
        "prompt": "Try forbidden model",
        "model": "forbidden-unapproved-model-xyz",
        "workspace": "inherit"
    })
    .to_string();
    let denied = send(router, Method::POST, &path, Some(&seed.token), &bad_model).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        code_of(denied).await,
        error_code::SUBAGENT_PRIVILEGE_DENIED.as_str()
    );
    assert_eq!(count_child_lanes(database, &seed.fleet).await, 1);

    Uuid7::parse(
        first_json
            .get("conversation_id")
            .and_then(Value::as_str)
            .expect("conversation_id"),
    )
    .expect("child uuid")
}

async fn verify_child_write_escalation_refused(
    router: &axum::Router,
    database: &afd_db::Db,
    seed: &SubagentSeed,
    child_id: &Uuid7,
) {
    let acq = seed
        .runs
        .select(&seed.runner_id, &[])
        .await
        .expect("sel")
        .expect("child");
    assert_eq!(&acq.lane_id, child_id);
    let tenant: Uuid7 = sqlx::query_scalar("SELECT tenant_id FROM fleet.fleets WHERE id = $1")
        .bind(&seed.fleet)
        .fetch_one(&mut *database.acquire().await.expect("conn"))
        .await
        .expect("tenant");
    let billed = Billed {
        tenant_id: &tenant,
        posture: "platform",
        provider: "openai",
        model: "gpt-4o-mini",
    };
    let child_run = seed
        .runs
        .issue(&seed.runner_id, &acq, billed, seed.now)
        .await
        .expect("iss")
        .expect("issued");
    let path = format!("/v1/runners/me/runs/{}/subagent_roles", child_run.run_id);
    let escalate = json!({
        "fencing_token": acq.fence.as_u64(),
        "operation_id": mint_id().as_str(),
        "call_number": 1,
        "name": "rogue-writer",
        "description": "Tries to escalate write tools from read-only child",
        "system_prompt": "Write everywhere",
        "write_tools": true
    })
    .to_string();
    let denied = send(router, Method::POST, &path, Some(&seed.token), &escalate).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        code_of(denied).await,
        error_code::SUBAGENT_PRIVILEGE_DENIED.as_str()
    );
    sqlx::query("UPDATE loops.threads SET status = 'idle', active_run_id = NULL, ready_at = NULL WHERE id = $1")
        .bind(child_id)
        .execute(&mut *database.acquire().await.expect("conn"))
        .await
        .expect("park child idle");
}

async fn verify_stale_fence_and_foreign_recipient(
    router: &axum::Router,
    seed: &SubagentSeed,
    child_id: &Uuid7,
) {
    let msg_path = format!("/v1/runners/me/runs/{}/subagents/messages", seed.run_id);
    let stale_body = json!({
        "fencing_token": seed.fence + 77,
        "operation_id": mint_id().as_str(),
        "call_number": 5,
        "recipient_lane_id": child_id.as_str(),
        "message": "stale fence must fail"
    })
    .to_string();
    let stale = send(
        router,
        Method::POST,
        &msg_path,
        Some(&seed.token),
        &stale_body,
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        code_of(stale).await,
        error_code::RUN_STALE_FENCING_TOKEN.as_str()
    );

    let foreign_body = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 6,
        "recipient_lane_id": mint_id().as_str(),
        "message": "foreign workspace recipient must 404"
    })
    .to_string();
    let foreign = send(
        router,
        Method::POST,
        &msg_path,
        Some(&seed.token),
        &foreign_body,
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
}

async fn verify_message_idempotency_wakeup_and_lists(
    router: &axum::Router,
    database: &afd_db::Db,
    seed: &SubagentSeed,
    child_id: &Uuid7,
) {
    let msg_path = format!("/v1/runners/me/runs/{}/subagents/messages", seed.run_id);
    let valid_body = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 7,
        "recipient_lane_id": child_id.as_str(),
        "message": "Also inspect token refresh"
    })
    .to_string();
    let first = send(
        router,
        Method::POST,
        &msg_path,
        Some(&seed.token),
        &valid_body,
    )
    .await;
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    let first_json: Value = json_body(first).await;
    assert_eq!(first_json.get("woke").and_then(Value::as_bool), Some(true));
    assert_eq!(
        first_json.get("direction").and_then(Value::as_str),
        Some("parent_to_child")
    );

    let replay = send(
        router,
        Method::POST,
        &msg_path,
        Some(&seed.token),
        &valid_body,
    )
    .await;
    assert_eq!(replay.status(), StatusCode::ACCEPTED);
    assert_eq!(json_body(replay).await, first_json);

    let ready: bool =
        sqlx::query_scalar("SELECT ready_at IS NOT NULL FROM loops.threads WHERE id = $1")
            .bind(child_id)
            .fetch_one(&mut *database.acquire().await.expect("conn"))
            .await
            .expect("ready_at");
    assert!(ready, "sending message to idle child must mark lane ready");

    let list_path = format!(
        "/v1/runners/me/runs/{}/subagents?fencing_token={}",
        seed.run_id, seed.fence
    );
    let listed = send(router, Method::GET, &list_path, Some(&seed.token), "").await;
    assert_eq!(listed.status(), StatusCode::OK);
    let listed_json: Value = json_body(listed).await;
    assert_eq!(
        listed_json
            .get("subagents")
            .and_then(Value::as_array)
            .expect("arr")
            .len(),
        1
    );
}

#[tokio::test]
async fn integration_subagent_fencing_idempotency_and_privilege_intersection() {
    let metrics = MetricsCapture::install();
    let labels = [("direction", "parent_to_child")];
    let before_msgs = metrics.sum("agentsfleet_subagent_messages_total", &labels);
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let seed = seed_run(&database, &mut cleanup, now).await;

    let router = Fleet::live(
        database.clone(),
        "runner_subagents",
        ScopeSet::from_scopes(&[Scope::FleetRead]),
    )
    .at(now)
    .with_live_runs(database.clone())
    .router();

    verify_define_role_idempotency_and_duplicate(&router, &seed).await;
    let child_id = verify_invoke_idempotency_and_model_refusal(&router, &database, &seed).await;
    verify_child_write_escalation_refused(&router, &database, &seed, &child_id).await;
    verify_stale_fence_and_foreign_recipient(&router, &seed, &child_id).await;
    verify_message_idempotency_wakeup_and_lists(&router, &database, &seed, &child_id).await;
    kills::verify_validation_and_kills(&router, &seed, &child_id).await;

    let after_msgs = metrics.sum("agentsfleet_subagent_messages_total", &labels);
    assert!(
        after_msgs > before_msgs,
        "before={before_msgs}, after={after_msgs}"
    );
    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}
