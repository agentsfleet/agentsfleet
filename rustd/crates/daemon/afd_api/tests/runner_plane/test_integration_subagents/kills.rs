//! Subagent HTTP validation refusals plus single-child and kill-all routes.

use af_core::id::Uuid7;
use afd_db::test_util::mint_id;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::seed::SubagentSeed;
use crate::harness::{json_body, send};

pub(super) async fn verify_validation_and_kills(
    router: &axum::Router,
    seed: &SubagentSeed,
    first_child: &Uuid7,
) {
    // 1. Validation refusal (`garde` rule on empty name -> 400).
    let roles_path = format!("/v1/runners/me/runs/{}/subagent_roles", seed.run_id);
    let invalid = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 90,
        "name": "",
        "description": "Empty name",
        "system_prompt": "Invalid"
    })
    .to_string();
    let bad = send(
        router,
        Method::POST,
        &roles_path,
        Some(&seed.token),
        &invalid,
    )
    .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // 2. Spawn a second child so we exercise both `DELETE .../subagents/{id}` and `DELETE .../subagents`.
    let invoke_path = format!("/v1/runners/me/runs/{}/subagents", seed.run_id);
    let second_body = json!({
        "fencing_token": seed.fence,
        "operation_id": mint_id().as_str(),
        "call_number": 91,
        "type_name": "auditor",
        "role": "Second Auditor",
        "prompt": "Check routes",
        "workspace": "inherit"
    })
    .to_string();
    let spawned = send(
        router,
        Method::POST,
        &invoke_path,
        Some(&seed.token),
        &second_body,
    )
    .await;
    assert_eq!(spawned.status(), StatusCode::CREATED);
    let spawned_json: Value = json_body(spawned).await;
    let second_child = spawned_json
        .get("conversation_id")
        .and_then(Value::as_str)
        .expect("second conversation_id");

    // 3. Kill one child by UUIDv7 (`manage::kill_one` + `kill_response`).
    let kill_one_path = format!(
        "/v1/runners/me/runs/{}/subagents/{first_child}?fencing_token={}",
        seed.run_id, seed.fence
    );
    let killed_one = send(
        router,
        Method::DELETE,
        &kill_one_path,
        Some(&seed.token),
        "",
    )
    .await;
    assert_eq!(killed_one.status(), StatusCode::OK);
    let one_json: Value = json_body(killed_one).await;
    assert_eq!(
        one_json.get("cancelled_count").and_then(Value::as_u64),
        Some(1)
    );

    // 4. Kill all remaining descendant subagents (`manage::kill_all`).
    let kill_all_path = format!(
        "/v1/runners/me/runs/{}/subagents?fencing_token={}",
        seed.run_id, seed.fence
    );
    let killed_all = send(
        router,
        Method::DELETE,
        &kill_all_path,
        Some(&seed.token),
        "",
    )
    .await;
    assert_eq!(killed_all.status(), StatusCode::OK);
    let all_json: Value = json_body(killed_all).await;
    let ids = all_json
        .get("cancelled_ids")
        .and_then(Value::as_array)
        .expect("cancelled_ids");
    assert!(ids.iter().any(|v| v.as_str() == Some(second_child)));
}
