//! Access decisions replay the asking tool call from the full record or trace.

use af_wire::access_verb::{AccessRequest, waiting_for_access};
use af_wire::fold::{FoldRequest, FoldedInput};
use af_wire::tool_detail::ToolCallRecordsRequest;
use af_wire::tool_trace::{ToolCallStatus, ToolTrace, ToolTraceCall};
use afd_approval::{Decision, Requested};
use afd_fleet::run::{Verdict, access::AccessAsked};
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use serde_json::{Value, json};

use super::access::{Live, SENTRY, answer, holds_sentry};
use super::access_consent::{
    connected_priya, deliver_next, report_delivered, report_silent_waiting,
    report_silent_waiting_with_trace, run_identity,
};
use super::*;
use crate::grants::GITHUB;

// Value: protects=the connection can silently approve a GitHub request
// and the resumed model still receives the exact requested scope;
// fails_when=the full record's empty output drops the approved tool call;
// seam=request_access, tool records, terminal report and assignment over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_connection_access_replays_a_silent_tool_record() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let scope =
        json!({"repositories": ["agentsfleet/linkwarden"], "access": "write", "base": "dev"});
    let asked = ask_numbered_access(&fixtures, &live, 2, GITHUB, Some(&scope)).await;
    assert!(asked.approved_by_connection);
    let arguments = json!({"name": GITHUB, "scope": scope});
    let earlier =
        json!({"name": GITHUB, "scope": {"repositories": ["agentsfleet/docs"], "access": "read"}});
    record_access_calls(
        &fixtures,
        &live,
        live.ready.turn_id.as_str(),
        &[(earlier, ""), (arguments.clone(), "")],
    )
    .await;
    let _ = report_silent_waiting(&fixtures, &live).await;
    let (_, resumed) = deliver_next(
        &fixtures,
        &live.ready,
        "the connection's approval is selectable",
        "the runner gets the connection's approval",
    )
    .await;
    assert_replayed_access(&resumed, &arguments, "The access request was approved.");
    fixtures.cleanup().await;
}

// Value: protects=the same scope survives when only the runner's saved trace
// is available; fails_when=a zero-line trace without output_head is skipped;
// seam=request_access, terminal trace and assignment over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_connection_access_replays_a_silent_tool_trace() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let scope =
        json!({"repositories": ["agentsfleet/linkwarden"], "access": "write", "base": "dev"});
    let asked = ask_numbered_access(&fixtures, &live, 2, GITHUB, Some(&scope)).await;
    assert!(asked.approved_by_connection);
    let arguments = json!({"name": GITHUB, "scope": scope});
    let (_, fence) = run_identity(&live.payload);
    let trace = access_call_trace(fence, 2, &arguments, "");
    let _ = report_silent_waiting_with_trace(&fixtures, &live, Some(&trace)).await;
    let (_, resumed) = deliver_next(
        &fixtures,
        &live.ready,
        "the connection's approval is selectable",
        "the runner gets the connection's approval",
    )
    .await;
    assert_replayed_access(&resumed, &arguments, "The access request was approved.");
    fixtures.cleanup().await;
}

// Value: protects=a person approving or denying access to a secret answers
// the call from the folded turn; fails_when=the assignment has an empty or
// different tool call; seam=fold, request_access, decision and assignment.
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
    // Revocation makes this a fresh human decision even with workspace defaults.
    afd_db::test_util::GrantSeed::new(
        &live.ready.fleet,
        SENTRY,
        afd_api_wire::grant::grant_type::SECRET,
        afd_api_wire::grant::status::REVOKED,
    )
    .revoked(fixtures.enrolled_at())
    .insert(&mut *fixtures.database.acquire().await.expect("grant connection"))
    .await
    .expect("revoked secret grant");
    let (run, fence) = run_identity(&live.payload);
    let folded = fold_access_follow_up(&fixtures, &live, &run, fence).await;
    let asked = ask_numbered_access(&fixtures, &live, 2, SENTRY, None).await;
    let Requested::Raised { gate, .. } = asked.requested else {
        unreachable!("expected a card for the secret");
    };
    let approved = decision == Decision::Approved;
    let waiting = Box::pin(report_folded_wait(
        &fixtures,
        &live,
        &folded.turn_id,
        approved,
    ))
    .await;
    answer(&fixtures, &live.ready.fleet, &gate, decision).await;
    let resumed = Box::pin(resume_after_folded_reply(&fixtures, &live, &folded)).await;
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

async fn report_folded_wait(
    fixtures: &Fixtures,
    live: &Live,
    folded_turn: &str,
    full_record: bool,
) -> String {
    let waiting = waiting_for_access(SENTRY);
    let trace = if full_record {
        record_access_calls(
            fixtures,
            live,
            folded_turn,
            &[
                (json!({"host": SENTRY}), &waiting),
                (json!({"name": SENTRY}), &waiting),
            ],
        )
        .await;
        None
    } else {
        // The trace still settles the run if the full records could not be stored.
        let (_, fence) = run_identity(&live.payload);
        Some(access_call_trace(
            fence,
            2,
            &json!({"name": SENTRY}),
            &waiting,
        ))
    };
    let _ = report_silent_waiting_with_trace(fixtures, live, trace.as_deref()).await;
    waiting
}

async fn ask_numbered_access(
    fixtures: &Fixtures,
    live: &Live,
    number: u64,
    name: &str,
    scope: Option<&Value>,
) -> AccessAsked {
    let (run, fence) = run_identity(&live.payload);
    let request = garde::Unvalidated::new(AccessRequest {
        fencing_token: fence,
        call_number: Some(number),
        name: Some(name.into()),
        host: None,
        evidence: None,
        scope: scope.and_then(Value::as_object).cloned(),
    })
    .validate()
    .expect("numbered access request");
    fixtures
        .plane_with_approvals()
        .request_access(&live.ready.runner, run, &request, fixtures.enrolled_at())
        .await
        .expect("the access request is answered")
}

async fn resume_after_folded_reply(
    fixtures: &Fixtures,
    live: &Live,
    folded: &FoldedInput<'_>,
) -> Value {
    // Waiting does not settle folded replies. The queued steer is older
    // than the answer to the card, so it runs first on its own turn.
    let (turn, reopened) = deliver_next(
        fixtures,
        &live.ready,
        "the queued steer is selectable",
        "the steer can run",
    )
    .await;
    assert_eq!(turn.as_str(), folded.turn_id);
    let (reopened_run, _) = run_identity(&reopened);
    Box::pin(report_delivered(
        fixtures,
        &live.ready,
        &reopened_run,
        Verdict::Succeeded,
    ))
    .await;
    let (_, resumed) = deliver_next(
        fixtures,
        &live.ready,
        "the access decision continuation is selectable",
        "the runner gets its continuation",
    )
    .await;
    resumed
}

fn access_call_trace(fence: u64, number: u64, arguments: &Value, output: &str) -> String {
    let call = ToolTraceCall {
        call_id: format!("{fence}:{number}").into(),
        name: "request_access".into(),
        arguments: arguments.as_object().expect("access arguments").clone(),
        status: ToolCallStatus::Succeeded,
        output_head: (!output.is_empty()).then_some(output.into()),
        output_tail: None,
        output_line_count: Some(u64::try_from(output.lines().count()).expect("output lines")),
        exit_code: None,
        duration_ms: 5,
        changes: Vec::new(),
        sources: Vec::new(),
    };
    serde_json::to_string(&ToolTrace {
        calls: vec![call],
        sources_in_items: false,
    })
    .expect("serialize the saved trace")
}

pub(super) fn assert_replayed_access(payload: &Value, arguments: &Value, output: &str) {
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
            sender_id: None,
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

pub(super) async fn record_access_calls(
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
