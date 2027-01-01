//! Task verbs refuse well-formed JSON that breaks a declared bound before any store.
//!
//! Every body and query here deserialises; only its `garde` bound is wrong. A
//! bound that stopped being checked would send the request on to the absent
//! datastore, which answers 503 rather than the 400 asserted here, so each
//! refusal also carries its admitted twin.

use afd_auth::runner::Liveness;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{FLEET_ID, RUN_ID, RUNNER_TOKEN, code_of};
use crate::harness::{Fleet, runner_id, send};

/// A second `UUIDv7`, for the identifiers a body names beside the run.
const ITEM_ID: &str = "01924f4e-0000-7000-8000-00000000b0b0";

fn tasks(resource: &str) -> String {
    format!("/v1/runners/me/runs/{RUN_ID}/durable_tasks/{resource}")
}

fn router() -> axum::Router {
    Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router()
}

/// The out-of-bounds request is refused as malformed, and its in-bounds twin is
/// admitted to the store, which the suite leaves unreachable.
async fn bounded(
    router: &axum::Router,
    method: Method,
    refused: (&str, &Value),
    admitted: (&str, &Value),
) {
    let body = |value: &Value| {
        if value.is_null() {
            String::new()
        } else {
            value.to_string()
        }
    };
    let response = send(
        router,
        method.clone(),
        refused.0,
        Some(RUNNER_TOKEN),
        &body(refused.1),
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "{} {}",
        refused.0,
        refused.1
    );
    assert_eq!(code_of(response).await, "UZ-REQ-001", "{}", refused.0);
    let response = send(
        router,
        method,
        admitted.0,
        Some(RUNNER_TOKEN),
        &body(admitted.1),
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "{} {}",
        admitted.0,
        admitted.1
    );
    assert_eq!(code_of(response).await, "UZ-INTERNAL-001", "{}", admitted.0);
}

fn publication(changes: &Value) -> Value {
    json!({"operation_id": ITEM_ID, "fencing_token": 7,
        "durable_task": {"durable_task_id": FLEET_ID, "generation": 1}, "source_item_id": ITEM_ID,
        "covered_input_sequence": 0, "expected_head": "0".repeat(40),
        "tested_tree": "1".repeat(40), "changes": changes})
}

// Value: protects=a change and a goal check of any size one runner message
// carries reach the task store; fails_when=a route is left at the 2 MiB a
// router takes by default; seam=the built router, past that size and past the
// message's own.
#[tokio::test]
async fn a_publication_and_a_goal_check_are_read_up_to_one_runner_message() {
    use af_wire::protocol::MESSAGE_BYTES_MAX;
    let router = router();
    let decision = |evidence: &str| {
        json!({"operation_id": ITEM_ID, "fencing_token": 7, "source_turn_id": RUN_ID,
            "assessment": {"kind": "goal", "action_group_id": ITEM_ID},
            "evidence": {"output": evidence}})
    };
    let change = |contents: &str| publication(&json!([{"path": "a.bin", "contents": contents}]));
    let (large, too_large) = ("A".repeat(3 * 1024 * 1024), "A".repeat(MESSAGE_BYTES_MAX));
    for (route, read, refused) in [
        (tasks("effects"), change(&large), change(&too_large)),
        (tasks("decisions"), decision(&large), decision(&too_large)),
    ] {
        for (body, expected) in [
            (read, StatusCode::SERVICE_UNAVAILABLE),
            (refused, StatusCode::PAYLOAD_TOO_LARGE),
        ] {
            let body = body.to_string();
            let answer = send(&router, Method::POST, &route, Some(RUNNER_TOKEN), &body).await;
            assert_eq!(answer.status(), expected, "{route}, {} bytes", body.len());
        }
    }
}

#[tokio::test]
async fn a_publication_with_no_change_is_refused_before_the_durable_task_store() {
    let router = router();
    let route = tasks("effects");
    bounded(
        &router,
        Method::POST,
        (&route, &publication(&json!([]))),
        (
            &route,
            &publication(&json!([{"path": "README.md", "contents": "aGk="}])),
        ),
    )
    .await;
}

#[tokio::test]
async fn a_publication_page_for_a_short_durable_task_id_or_no_rows_is_refused() {
    let router = router();
    let route = tasks("effects");
    let admitted = format!("{route}?fencing_token=7&durable_task_id={FLEET_ID}");
    for refused in [
        format!("{route}?fencing_token=7&durable_task_id=short"),
        format!("{route}?fencing_token=7&durable_task_id={FLEET_ID}&limit=0"),
    ] {
        bounded(
            &router,
            Method::GET,
            (&refused, &Value::Null),
            (&admitted, &Value::Null),
        )
        .await;
    }
}

#[tokio::test]
async fn a_decision_receipt_with_a_status_outside_http_is_refused() {
    let router = router();
    let route = tasks(&format!("decisions/{ITEM_ID}"));
    let receipt = |status: u16| {
        json!({"fencing_token": 7, "receipt": {"outcome": "unknown", "cause": {
            "reason": "provider_status", "status": status,
            "retry_delay": {"kind": "unspecified"}}}})
    };
    for status in [99, 600] {
        bounded(
            &router,
            Method::PATCH,
            (&route, &receipt(status)),
            (&route, &receipt(429)),
        )
        .await;
    }
}

#[tokio::test]
async fn an_interpretation_with_no_items_is_refused() {
    let router = router();
    let route = tasks("bindings");
    let response = send(
        &router,
        Method::POST,
        &route,
        Some(RUNNER_TOKEN),
        &json!({"fencing_token": 7, "source_turn_id": ITEM_ID,
            "operation_id": ITEM_ID, "items": []})
        .to_string(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(code_of(response).await, "UZ-REQ-001");
}

#[tokio::test]
async fn an_input_receipt_naming_a_non_uuid_operation_is_refused() {
    let router = router();
    let route = tasks("input-receipts");
    let receipt = |operation: &str| {
        json!({"fencing_token": 7, "operation_id": operation, "source_turn_id": ITEM_ID,
            "item_id": ITEM_ID, "mode": "queued"})
    };
    for operation in ["not-a-uuid", "01924F4E-0000-6000-8000-00000000B0B0", "é"] {
        bounded(
            &router,
            Method::POST,
            (&route, &receipt(operation)),
            (&route, &receipt(ITEM_ID)),
        )
        .await;
    }
}

#[tokio::test]
async fn a_checkpoint_read_under_a_malformed_pin_is_refused() {
    let router = router();
    let checkpoint = tasks(&format!("checkpoints/{ITEM_ID}"));
    for resource in [
        format!("{checkpoint}/objects"),
        format!("{checkpoint}/pages/{FLEET_ID}"),
    ] {
        let admitted = format!("{resource}?fencing_token=7&pin_id={ITEM_ID}");
        for pin in ["short", "01924F4E-0000-7000-8000-00000000B0B0"] {
            let refused = format!("{resource}?fencing_token=7&pin_id={pin}");
            bounded(
                &router,
                Method::GET,
                (&refused, &Value::Null),
                (&admitted, &Value::Null),
            )
            .await;
        }
    }
}

#[tokio::test]
async fn durable_task_file_reads_refuse_malformed_queries_and_paths_before_storage() {
    let router = router();
    let list_route = tasks(&format!("{ITEM_ID}/files"));
    let admitted_list = format!("{list_route}?fencing_token=7");
    for refused in [
        list_route.clone(),
        format!("{list_route}?fencing_token=18446744073709551615"),
        format!("{list_route}?fencing_token=7&limit=0"),
        format!("{list_route}?fencing_token=7&limit=101"),
        format!("{list_route}?fencing_token=7&limit=abc"),
        format!("{list_route}?fencing_token=7&extra=1"),
        format!("{list_route}?fencing_token=7&fencing_token=8"),
        format!("{list_route}?fencing_token=7&starting_after="),
        format!("{list_route}?fencing_token=7&starting_after=%FF"),
        format!("{list_route}?fencing_token=7&starting%5Fafter=%FF"),
        format!("{list_route}?fencing_token=7&starting_after=..%2Fescape"),
        tasks("not-a-uuid/files?fencing_token=7"),
    ] {
        bounded(
            &router,
            Method::GET,
            (&refused, &Value::Null),
            (&admitted_list, &Value::Null),
        )
        .await;
    }
    let empty_limit = send(
        &router,
        Method::GET,
        &format!("{list_route}?fencing_token=7&limit="),
        Some(RUNNER_TOKEN),
        "",
    )
    .await;
    assert_eq!(empty_limit.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code_of(empty_limit).await, "UZ-INTERNAL-001");

    let dl_route = tasks(&format!("{ITEM_ID}/files/download"));
    let admitted_dl = format!("{dl_route}?fencing_token=7&path=out%2Fcheckpoint.txt");
    for refused in [
        format!("{dl_route}?fencing_token=7"),
        format!("{dl_route}?fencing_token=7&path="),
        format!("{dl_route}?fencing_token=7&path=%FF"),
        format!("{dl_route}?fencing_token=7&%70ath=%FF"),
        format!("{dl_route}?fencing_token=7&%70ath=%ZZ"),
        format!("{dl_route}?fencing_token=7&path=..%2Fescape"),
        format!("{dl_route}?fencing_token=7&path=%2Fetc%2Fpasswd"),
        format!("{dl_route}?fencing_token=18446744073709551615&path=out%2Fcheckpoint.txt"),
    ] {
        let response = send(&router, Method::GET, &refused, Some(RUNNER_TOKEN), "").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(code_of(response).await, "UZ-REQ-001", "{refused}");
    }
    let admitted = send(&router, Method::GET, &admitted_dl, Some(RUNNER_TOKEN), "").await;
    assert_eq!(admitted.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code_of(admitted).await, "UZ-DT-009");
}
