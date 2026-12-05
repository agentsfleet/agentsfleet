//! What a workspace's GitHub connection never approves on its own: a secret,
//! a grant a person revoked, and a turn another fleet started, including that
//! turn's resumed continuation. Each still waits on a person.

use af_crypto::entropy::Entropy;
use af_wire::access_verb::waiting_for_access;
use afd_approval::{Decision, IntegrationGrants, Requested, Revocation};
use serde_json::{Value, json};

use super::access::{Live, SENTRY, answer, rows};
use super::access_consent::{ask_connected, deliver_next, report_silent_waiting, run_identity};
use super::access_history::{assert_replayed_access, record_access_calls};
use super::*;
use crate::grants::GITHUB;

// Value: protects=connection auto-approval never bypasses a person's gate for
// secrets or a previously revoked grant; fails_when=either resolves without a
// person; seam=RunService::request_access with afd_approval::Inbox wired.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secrets_and_revoked_grants_still_wait_on_a_person() {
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
    assert_secret_waits(&fixtures, &live, fence).await;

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

/// Asks for the Sentry secret, which the GitHub connection cannot approve.
async fn assert_secret_waits(fixtures: &Fixtures, live: &Live, fence: u64) {
    let secret = ask_connected(
        fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        SENTRY,
        None,
    )
    .await;
    assert!(!secret.approved_by_connection);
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

// Value: protects=a turn started by another fleet cannot widen GitHub access
// automatically, including on a resumed QuestionAnswer continuation after a
// person approves an earlier card; fails_when=either the initial fleet turn or
// its continuation auto-approves; seam=request_access with afd_approval::Inbox
// wired over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_actor_turn_still_waits_on_a_person() {
    let fixtures = Fixtures::create().await;
    let live = fleet_started_turn(&fixtures).await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");
    let fleet_turn = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/docs"], "access": "write"})),
    )
    .await;
    assert!(!fleet_turn.approved_by_connection);
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (1, 1));
    let Requested::Raised { gate, .. } = fleet_turn.requested else {
        unreachable!("expected a pending card for the fleet-started turn");
    };
    let waiting = waiting_for_access(GITHUB);
    record_access_calls(
        &fixtures,
        &live,
        live.ready.turn_id.as_str(),
        &[
            (
                json!({"name": GITHUB, "scope": {"repositories": ["agentsfleet/docs"], "access": "write"}}),
                &waiting,
            ),
            (
                json!({"name": GITHUB, "scope": {"repositories": ["agentsfleet/linkwarden"], "access": "write"}}),
                "An earlier request for github still waits on a person's approval; this run does not hold it.",
            ),
        ],
    )
    .await;
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    let _ = report_silent_waiting(&fixtures, &live).await;

    assert_resumed_widen_waits(&fixtures, &live).await;

    fixtures.cleanup().await;
}

/// Run 1 of a turn another fleet started, on a workspace that connected GitHub.
async fn fleet_started_turn(fixtures: &Fixtures) -> Live {
    let live = Live::issue(fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    sqlx::query("UPDATE thread.turns SET actor = $2 WHERE id = $1")
        .bind(&live.ready.turn_id)
        .bind(format!("fleet:{}", live.ready.fleet))
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("turn actor set to another fleet");
    live
}

/// Delivers the person-approved continuation and asserts a wider request from
/// it still waits on a person.
async fn assert_resumed_widen_waits(fixtures: &Fixtures, live: &Live) {
    let (_, run2) = deliver_next(
        fixtures,
        &live.ready,
        "the person-approved continuation is selectable",
        "Run 2 delivers",
    )
    .await;
    assert_replayed_access(
        &run2,
        &json!({"name": GITHUB, "scope": {"repositories": ["agentsfleet/docs"], "access": "write"}}),
        &format!(
            "{}\n\nThe access request was approved.",
            waiting_for_access(GITHUB)
        ),
    );
    let (run2_id, run2_fence) = run_identity(&run2);
    let resumed_widen = ask_connected(
        fixtures,
        &live.ready.runner,
        run2_id,
        run2_fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(
        !resumed_widen.approved_by_connection,
        "resumed continuation of a fleet-started turn must still wait on a person"
    );
}
