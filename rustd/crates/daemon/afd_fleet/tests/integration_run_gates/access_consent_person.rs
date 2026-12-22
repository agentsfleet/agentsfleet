//! Workspace defaults, explicit revocations and consent on a turn another fleet started.

use af_crypto::entropy::Entropy;
use afd_approval::{Decision, IntegrationGrants, Requested, Revocation};
use serde_json::{Value, json};

use super::access::{Live, SENTRY, answer};
use super::access_consent::ask_connected;
use super::*;
use crate::grants::GITHUB;

// Value: protects=workspace secrets receive connection consent and an explicit
// revoke requires a new decision; seam=RunService::request_access with a live inbox.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workspace_secret_is_approved_and_revoked_grant_waits_on_a_person() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    fixtures
        .store_secret(
            &live.workspace,
            SENTRY,
            &json!({"host": "sentry.io", "token": "fixture"}),
        )
        .await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");
    assert_workspace_secret_approved(&fixtures, &live, fence).await;

    let scope = json!({"repositories": ["agentsfleet/linkwarden"], "access": "read"});
    let first = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(scope.clone()),
    )
    .await;
    assert!(first.approved_by_connection);
    revoke_by_person(&fixtures, &live, first.requested.grant()).await;
    assert_reopened_waits(&fixtures, &live, fence, scope).await;

    fixtures.cleanup().await;
}

/// The stored workspace secret carries its own connection consent.
async fn assert_workspace_secret_approved(fixtures: &Fixtures, live: &Live, fence: u64) {
    let secret = ask_connected(
        fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        SENTRY,
        None,
    )
    .await;
    assert!(secret.approved_by_connection);
    assert!(matches!(secret.requested, Requested::Raised { .. }));
}

/// Revokes the fleet's GitHub grant through the route a person's Revoke calls.
pub(super) async fn revoke_by_person(fixtures: &Fixtures, live: &Live, grant: &Uuid7) {
    let revoked = IntegrationGrants::new(fixtures.database.clone(), Entropy::new())
        .revoke(&live.workspace, &live.ready.fleet, grant)
        .await
        .expect("person revoke succeeds");
    assert_eq!(revoked, Revocation::Revoked);
}

/// Asks again for the revoked `scope`, which reopens the card for a person
/// rather than approving, and denies it.
async fn assert_reopened_waits(fixtures: &Fixtures, live: &Live, fence: u64, scope: Value) {
    let reopened = ask_connected(
        fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(scope),
    )
    .await;
    assert!(
        matches!(
            reopened.requested,
            Requested::Raised {
                reopened_revoked: true,
                ..
            }
        ),
        "{reopened:?}"
    );
    assert!(!reopened.approved_by_connection);
    let Requested::Raised { gate, .. } = reopened.requested else {
        unreachable!("checked above");
    };
    answer(fixtures, &live.ready.fleet, &gate, Decision::Denied).await;
}

/// A turn another fleet started is answered by the workspace's connection, as
/// a person's turn is: connecting the integration was the consent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_turn_another_fleet_started_is_approved_by_the_connection() {
    let fixtures = Fixtures::create().await;
    let live = fleet_started_turn(&fixtures).await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");
    let asked = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/docs"], "access": "write"})),
    )
    .await;
    assert!(asked.approved_by_connection);
    assert!(matches!(asked.requested, Requested::Raised { .. }));

    fixtures.cleanup().await;
}

/// Run 1 of a turn another fleet started, on a workspace that connected GitHub.
async fn fleet_started_turn(fixtures: &Fixtures) -> Live {
    let live = Live::issue(fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    sqlx::query("UPDATE loops.active_turns SET actor = $2 WHERE id = $1")
        .bind(&live.ready.turn_id)
        .bind(format!("fleet:{}", live.ready.fleet))
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("turn actor set to another fleet");
    live
}
