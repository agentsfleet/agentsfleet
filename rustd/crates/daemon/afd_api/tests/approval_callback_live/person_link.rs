//! A Slack approval callback must name the Slack team and user
//! who pressed the button, and that pair must be a verified
//! `connector.person_links` row, before the gate resolves.

#![cfg(feature = "test-util")]

use af_core::error_code;
use afd_db::test_util::mint_id;

use super::fixture::SLACK_MEMBER;
use http::StatusCode;
use serde_json::{Value, json};

use super::{Fixture, callback, json_body};

#[tokio::test]
async fn integration_slack_approval_requires_linked_person() {
    let mut fixture = Fixture::create().await;
    fixture.seed().await;
    let router = fixture.router();

    // Unlinked Slack guest clicks Approve -> refused 403, gate stays pending.
    let unlinked_body = json!({
        "action_id": fixture.action.as_str(),
        "decision": "approve",
        "team": { "id": fixture.slack_team },
        "user": { "id": "U0STRANGER1" }
    })
    .to_string();
    let refused = callback(&router, fixture.fleet.as_str(), &unlinked_body).await;
    let status = refused.status();
    let document = json_body(refused).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{document}");
    assert_eq!(
        document.get("error_code").and_then(Value::as_str),
        Some(error_code::AUTH_FORBIDDEN.as_str())
    );
    let partial_identity = json!({
        "action_id": fixture.action.as_str(),
        "decision": "approve",
        "team": { "id": fixture.slack_team }
    })
    .to_string();
    let partial_resp = callback(&router, fixture.fleet.as_str(), &partial_identity).await;
    assert_eq!(partial_resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        json_body(partial_resp)
            .await
            .get("error_code")
            .and_then(Value::as_str),
        Some(error_code::AUTH_FORBIDDEN.as_str())
    );
    // A payload naming nobody answers for nobody.
    let anonymous =
        json!({"action_id": fixture.action.as_str(), "decision": "approve"}).to_string();
    let anonymous_resp = callback(&router, fixture.fleet.as_str(), &anonymous).await;
    assert_eq!(anonymous_resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        json_body(anonymous_resp)
            .await
            .get("error_code")
            .and_then(Value::as_str),
        Some(error_code::AUTH_FORBIDDEN.as_str())
    );
    let unknown_fleet = mint_id();
    let missing_resp = callback(&router, unknown_fleet.as_str(), &unlinked_body).await;
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(fixture.gate_state(&fixture.gate).await.0, "pending");
    assert_eq!(fixture.continuations(&fixture.event).await, 0);

    // Linked workspace member clicks Approve -> 200 OK, gate resolves and resumes.
    let linked_body = json!({
        "action_id": fixture.action.as_str(),
        "decision": "approve",
        "team": { "id": fixture.slack_team },
        "user": { "id": SLACK_MEMBER }
    })
    .to_string();
    let approved = callback(&router, fixture.fleet.as_str(), &linked_body).await;
    assert_eq!(approved.status(), StatusCode::OK);
    assert_eq!(fixture.gate_state(&fixture.gate).await.0, "approved");
    assert_eq!(fixture.continuations(&fixture.event).await, 1);

    fixture.cleanup().await;
}
