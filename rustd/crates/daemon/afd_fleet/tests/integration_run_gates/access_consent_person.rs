//! What a workspace's GitHub connection never approves on its own: a secret,
//! a grant a person revoked, and a turn another fleet started, including that
//! turn's resumed continuation. Each still waits on a person.

use af_crypto::entropy::Entropy;
use af_wire::access_verb::{AccessRequest, waiting_for_access};
use af_wire::fold::{FoldRequest, FoldedInput};
use af_wire::tool_detail::ToolCallRecordsRequest;
use afd_approval::{Decision, IntegrationGrants, Requested, Revocation};
use afd_fleet::run::Verdict;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use serde_json::{Value, json};

use super::access::{Live, SENTRY, answer, holds_sentry, rows};
use super::access_consent::{
    ask_connected, deliver_next, report_delivered, report_silent_waiting,
    report_silent_waiting_with_trace, run_identity,
};
use super::*;
use crate::grants::GITHUB;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_secret_access_replays_the_folded_request_and_decision() {
    for (decision, verdict) in [
        (Decision::Approved, "approved"),
        (Decision::Denied, "denied"),
    ] {
        Box::pin(assert_folded_access_replay(decision, verdict)).await;
    }
}

async fn assert_folded_access_replay(decision: Decision, verdict: &str) {
    let fixtures = Fixtures::create().await;
    let original = "Ask for the secret and tell me once you hold it.";
    let live = Live::with_request(&fixtures, &json!({"message": original}).to_string()).await;
    fixtures
        .store_secret(
            &live.workspace,
            SENTRY,
            &json!({"host": "sentry.io", "token": "fixture"}),
        )
        .await;
    let (run, fence) = run_identity(&live.payload);
    let folded = fold_access_follow_up(&fixtures, &live, &run, fence).await;
    let request = garde::Unvalidated::new(AccessRequest {
        fencing_token: fence,
        call_number: Some(2),
        name: Some(SENTRY.into()),
        host: None,
        evidence: None,
        scope: None,
    })
    .validate()
    .expect("numbered access request");
    let asked = fixtures
        .plane_with_approvals()
        .request_access(&live.ready.runner, run, &request, fixtures.enrolled_at())
        .await
        .expect("the access request is answered");
    let Requested::Raised { gate, .. } = asked.requested else {
        unreachable!("expected a card for the secret");
    };
    let waiting = waiting_for_access(SENTRY);
    let trace = if decision == Decision::Approved {
        record_access_calls(
            &fixtures,
            &live,
            &folded.turn_id,
            &[
                (json!({"host": SENTRY}), &waiting),
                (json!({"name": SENTRY}), &waiting),
            ],
        )
        .await;
        None
    } else {
        // The trace still settles the run if the full records could not be stored.
        Some(access_call_trace(fence, &waiting))
    };
    let _ = Box::pin(report_silent_waiting_with_trace(
        &fixtures,
        &live,
        trace.as_deref(),
    ))
    .await;
    answer(&fixtures, &live.ready.fleet, &gate, decision).await;
    // Waiting does not settle folded replies. The queued steer is older
    // than the answer to the card, so it runs first on its own turn.
    let (turn, reopened) = deliver_next(
        &fixtures,
        &live.ready,
        "the queued steer is selectable",
        "the steer can run",
    )
    .await;
    assert_eq!(turn.as_str(), folded.turn_id);
    let (reopened_run, _) = run_identity(&reopened);
    Box::pin(report_delivered(
        &fixtures,
        &live.ready,
        &reopened_run,
        Verdict::Succeeded,
    ))
    .await;
    let (_, resumed) = deliver_next(
        &fixtures,
        &live.ready,
        "the access decision continuation is selectable",
        "the runner gets its continuation",
    )
    .await;
    let approved = decision == Decision::Approved;
    assert_eq!(holds_sentry(&resumed), (approved, approved));
    assert_eq!(
        resumed
            .pointer("/history/0/message")
            .and_then(Value::as_str),
        Some(original)
    );
    assert_replayed_access(
        &resumed,
        &json!({"name": SENTRY}),
        &format!("{waiting}\n\nThe access request was {verdict}."),
    );
    fixtures.cleanup().await;
}

fn access_call_trace(fence: u64, waiting: &str) -> String {
    json!({"calls": [{
        "call_id": format!("{fence}:2"),
        "name": "request_access",
        "arguments": {"name": SENTRY},
        "status": "succeeded",
        "output_head": waiting,
        "duration_ms": 5
    }]})
    .to_string()
}

fn assert_replayed_access(payload: &Value, arguments: &Value, output: &str) {
    let calls = payload
        .pointer("/history/0/calls")
        .and_then(Value::as_array)
        .expect("tool calls");
    let [call] = calls.as_slice() else {
        unreachable!("expected one access call, got {calls:?}");
    };
    assert_eq!(
        call.get("tool").and_then(Value::as_str),
        Some("request_access")
    );
    assert_eq!(call.get("arguments"), Some(arguments));
    assert_eq!(call.get("output").and_then(Value::as_str), Some(output));
}

async fn fold_access_follow_up(
    fixtures: &Fixtures,
    live: &Live,
    run: &Uuid7,
    fence: u64,
) -> FoldedInput<'static> {
    Turns::for_tests(fixtures.database.clone(), afd_bus::test_util::unreachable())
        .admit(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Unrepeatable,
            fleet: &live.ready.fleet,
            workspace: &live.workspace,
            actor: "steer:fixture-person",
            event_type: af_wire::turn::TurnKind::Chat,
            request_json: r#"{"message":"Use the Sentry workspace secret."}"#,
            reply: Reply::None,
        })
        .await
        .expect("follow-up admitted");
    fixtures
        .plane()
        .folds(
            &live.ready.runner,
            run,
            &FoldRequest {
                fencing_token: fence,
                after_sequence: 0,
            },
        )
        .await
        .expect("the run reads its follow-up")
        .inputs
        .pop()
        .expect("one folded turn")
}

async fn record_access_calls(
    fixtures: &Fixtures,
    live: &Live,
    turn: &str,
    calls: &[(Value, &str)],
) {
    let (run, fence) = run_identity(&live.payload);
    let calls: Vec<_> = calls
        .iter()
        .enumerate()
        .map(|(index, (arguments, output))| {
            json!({
                "call_number": index + 1,
                "arguments": arguments,
                "truncated_arguments": false,
                "output": output,
                "output_line_count": output.lines().count(),
                "truncated": false,
                "turn_id": turn,
                "kind": "tool_call",
                "tool": "request_access",
                "status": "succeeded"
            })
        })
        .collect();
    let report = json!({"fencing_token": fence, "calls": calls}).to_string();
    let records: ToolCallRecordsRequest<'_> = serde_json::from_str(&report).expect("valid records");
    fixtures
        .plane()
        .record_tool_calls(
            &live.ready.runner,
            run.as_str(),
            &records,
            fixtures.enrolled_at(),
        )
        .await
        .expect("the asking run records its tool calls");
}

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
