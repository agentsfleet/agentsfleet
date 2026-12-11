//! Dimension 3.3: Slack approval callbacks carrying Slack user identity require
//! a verified `connector.person_links` row before resolving the gate.

#![cfg(feature = "test-util")]

use af_core::error_code;
use afd_db::test_util::mint_id;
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
        "team": { "id": "T0LINKTEST1" },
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
        "team": { "id": "T0LINKTEST1" }
    })
    .to_string();
    let partial_resp = callback(&router, fixture.fleet.as_str(), &partial_identity).await;
    assert_eq!(partial_resp.status(), StatusCode::FORBIDDEN);
    let unknown_fleet = mint_id();
    let missing_resp = callback(&router, unknown_fleet.as_str(), &unlinked_body).await;
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(fixture.gate_state(&fixture.gate).await.0, "pending");
    assert_eq!(fixture.continuations(&fixture.event).await, 0);

    // Link a real workspace member in connector.installs + connector.person_links.
    let install_id = mint_id();
    let mut conn = fixture.database.acquire().await.expect("db conn");
    sqlx::query(
        "INSERT INTO connector.installs (id, provider, external_account_id, workspace_id, created_at, updated_at) \
         VALUES ($1, 'slack', 'T0LINKTEST1', $2, NOW(), NOW())",
    )
    .bind(&install_id)
    .bind(&fixture.workspace)
    .execute(&mut *conn)
    .await
    .expect("install inserts");
    sqlx::query(
        "INSERT INTO connector.person_links (workspace_id, install_id, team_id, external_user_id, user_id, created_at, updated_at) \
         VALUES ($1, $2, 'T0LINKTEST1', 'U0MEMBER01', $3, NOW(), NOW())",
    )
    .bind(&fixture.workspace)
    .bind(&install_id)
    .bind(&fixture.user)
    .execute(&mut *conn)
    .await
    .expect("person link inserts");
    drop(conn);

    // Linked workspace member clicks Approve -> 200 OK, gate resolves and resumes.
    let linked_body = json!({
        "action_id": fixture.action.as_str(),
        "decision": "approve",
        "team": { "id": "T0LINKTEST1" },
        "user": { "id": "U0MEMBER01" }
    })
    .to_string();
    let approved = callback(&router, fixture.fleet.as_str(), &linked_body).await;
    assert_eq!(approved.status(), StatusCode::OK);
    assert_eq!(fixture.gate_state(&fixture.gate).await.0, "approved");
    assert_eq!(fixture.continuations(&fixture.event).await, 1);

    fixture.cleanup().await;
}
