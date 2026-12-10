//! Edge-case validation, sender-conditioned timer creation/listing, and 404 cancel
//! coverage for `/v1/runners/me/runs/{run_id}/timers`.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::{clock, error_code};
use afd_auth::scope::ScopeSet;
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TestDatabase, mint_id};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::integration_subagents::seed_run_for_timers;
use crate::harness::{Fleet, code_of, json_body, send};

#[tokio::test]
async fn integration_runner_timer_validation_cron_sender_and_missing_cancel() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let (run_id, fence, token) = seed_run_for_timers(&database, &mut cleanup, now).await;

    let router = Fleet::live(database.clone(), "runner_timers_edges", ScopeSet::EMPTY)
        .at(now)
        .with_live_runs(database.clone())
        .router();
    let base = format!("/v1/runners/me/runs/{run_id}/timers");
    let sender = mint_id();

    let bad_bodies = [
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 1, "prompt": "   ", "duration_seconds": 10 }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 2, "prompt": "zero iter", "duration_seconds": 10, "max_iterations": 0 }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 3, "prompt": "neither", "exact_timing": false }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 4, "prompt": "forbidden sender", "duration_seconds": 10, "timer_condition": "any", "cancel_sender_id": sender.as_str() }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 5, "prompt": "cron sender", "cron_expression": "*/5 * * * *", "cancel_sender_id": sender.as_str() }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 6, "prompt": "feb 31", "cron_expression": "0 0 31 2 *" }),
    ];
    for body in bad_bodies {
        let resp = send(
            &router,
            Method::POST,
            &base,
            Some(&token),
            &body.to_string(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
    }

    // Valid one-shot with `timer_condition: "sender"` + valid `cancel_sender_id`, plus valid cron (`never`).
    let ok_sender = json!({
        "fencing_token": fence,
        "item_id": mint_id().as_str(),
        "call_number": 10,
        "prompt": "wait for child",
        "duration_seconds": 30,
        "timer_condition": "sender",
        "cancel_sender_id": sender.as_str()
    });
    let resp = send(
        &router,
        Method::POST,
        &base,
        Some(&token),
        &ok_sender.to_string(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    let ok_cron = json!({
        "fencing_token": fence,
        "item_id": mint_id().as_str(),
        "call_number": 11,
        "prompt": "hourly tick",
        "cron_expression": "0 * * * *"
    });
    let resp = send(
        &router,
        Method::POST,
        &base,
        Some(&token),
        &ok_cron.to_string(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    // Listing covers both `CancelCondition::Sender` and `CancelCondition::Never` in `summary_of`.
    let listed = send(
        &router,
        Method::GET,
        &format!("{base}?fencing_token={fence}"),
        Some(&token),
        "",
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    let body: Value = json_body(listed).await;
    assert_eq!(
        body.get("timers")
            .and_then(Value::as_array)
            .expect("timers")
            .len(),
        2
    );

    // Cancelling an absent timer returns 404 SCHEDULE_NOT_FOUND.
    let missing_cancel = format!("{base}/{}?fencing_token={fence}", mint_id().as_str());
    let resp = send(&router, Method::DELETE, &missing_cancel, Some(&token), "").await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(code_of(resp).await, error_code::SCHEDULE_NOT_FOUND.as_str());

    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}
