//! PostgreSQL acknowledges native decision receipts before the root uses their answers.

mod loop_boundary;

use super::{FENCING, FencedVerbs, Host, RUN_ID};
use crate::client::Verb;
use crate::test_support::{Answer, drain, json, plane};
use af_core::id::Uuid7;
use af_wire::durable_task::{DecisionCallState, DecisionReservationInput};
use afr_tools::{RunVerbs as _, Unanswered};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

const CALL: &str = "019f0000-0000-7000-8000-000000000001";

fn input() -> DecisionReservationInput {
    DecisionReservationInput {
        operation_id: CALL.to_owned(),
        fencing_token: 0,
        source_turn_id: CALL.to_owned(),
        assessment: af_wire::durable_task::DecisionAssessment::Goal {
            action_group_id: CALL.to_owned(),
        },
        durable_task: None,
        retry_of: None,
        evidence: serde_json::json!({}),
    }
}

fn dispatch(api: &str, purpose: &str) -> serde_json::Value {
    let threshold = serde_json::json!({"probability_bps":9000,"confidence_bps":9000});
    serde_json::json!({"status":"dispatch","call_id":CALL,"dispatch":{
        "assessment_id":CALL,"attempt":0,"api_key":"fixture-secret-never-sent",
        "expires_at":af_core::clock::after(af_core::clock::now(),std::time::Duration::from_secs(30)),
        "assignment":{"revision_id":CALL,"profile":{
            "model_id":CALL,"revision":"reviewed-1","api":api,
            "endpoint":"https://decision.invalid/v1","model":"fixture-model",
            "capabilities":{"noul":true,"choice":true,"score":true},
            "input_max_bytes":24576
        },
        "goal":{"questions_revision":"dt-goal-v1","statement_min_bps":9000,
            "continue_action":threshold,"wait":threshold}},
        "request":{"call_id":CALL,"purpose":purpose,"state":{"durable_task":{"durable_task_id":CALL},"source_turn_id":CALL},
            "questions":[{"name":"matches","question":{"type":"noul","instructions":"Does the evidence match?",
                "criteria":{"true":"It matches","false":"It does not match"}}}]}
    }})
}

fn acknowledged() -> serde_json::Value {
    serde_json::json!({"call_id":CALL,"state":"not_sent","replayed":false,
        "disposition":"unusable","charged_nanos":"0"})
}

#[tokio::test]
async fn preflight_failures_are_recorded_and_never_return_semantic_authority() {
    for (api, purpose, fault) in [
        ("typesafe", "goal", "cancelled"),
        ("openai", "goal", "expired"),
        ("perplexity", "goal", "profile"),
        ("cloudflare", "goal", "request"),
        ("typesafe", "goal", "endpoint"),
    ] {
        assert_preflight(api, purpose, fault).await;
    }
}

async fn assert_preflight(api: &'static str, purpose: &str, fault: &'static str) {
    let reservation = failed_dispatch(api, purpose, fault);
    let (plane, mut calls) = plane(move |call| preflight_reply(call, &reservation, fault));
    let host = Host::new();
    if fault == "cancelled" {
        host.stop.cancel();
    }
    let run = Uuid7::parse(RUN_ID).unwrap();
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    let result = verbs.durable_task_decision(input()).await.unwrap();
    assert_eq!(result.state, DecisionCallState::NotSent);
    assert!(result.recorded.is_none());
    let mut requests = drain(&mut calls);
    crate::test_support::bounded("native decision progress", async {
        while requests
            .iter()
            .filter(|call| call.verb == Verb::Progress)
            .count()
            < 2
        {
            requests.push(calls.recv().await.unwrap());
        }
    })
    .await;
    assert_preflight_requests(&requests, api, purpose);
    assert_eq!(drain(&mut calls).len(), 0);
}

/// `agentsfleetd` answers a key nobody has set with a 500, and a person reads why.
#[tokio::test]
async fn a_check_without_a_key_says_so_although_the_answer_is_a_server_error() {
    let (plane, _calls) = plane(|call| {
        Answer::Fail(crate::error::unavailable_with_body(
            call.verb,
            500,
            br#"{"error_code":"UZ-PROVIDER-009"}"#,
        ))
    });
    let (run, host) = (Uuid7::parse(RUN_ID).unwrap(), Host::new());
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    assert_eq!(
        verbs.durable_task_decision(input()).await.err(),
        Some(Unanswered::Refused(Some(
            af_core::error_code::PROVIDER_PLATFORM_KEY_MISSING
        )))
    );
}

fn preflight_reply(
    call: &crate::client::Call,
    reservation: &serde_json::Value,
    _fault: &str,
) -> Answer {
    match call.verb {
        Verb::DurableTaskDecisionReserve => {
            let sent: DecisionReservationInput =
                serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
            assert_eq!(sent.fencing_token, FENCING);
            assert!(sent.retry_of.is_none());
            json(reservation)
        }
        Verb::DurableTaskDecisionRecord => {
            let receipt: serde_json::Value =
                serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
            assert_eq!(*receipt.get("fencing_token").unwrap(), FENCING);
            assert_eq!(*receipt.pointer("/receipt/outcome").unwrap(), "not_sent");
            assert_eq!(*receipt.pointer("/receipt/cause").unwrap(), "preflight");
            json(&acknowledged())
        }
        Verb::Progress => json(&serde_json::json!({})),
        _ => Answer::Fail(crate::error::config("unexpected decision request")),
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_receipt_reply_retries_from_memory_without_reserving_another_dispatch() {
    let reservations = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&reservations);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let saved = Arc::clone(&bodies);
    let (plane, mut calls) = plane(receipt_retries(count, saved));
    let host = Host::new();
    host.stop.cancel();
    let run = Uuid7::parse(RUN_ID).unwrap();
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    assert_eq!(
        verbs.durable_task_decision(input()).await.unwrap().state,
        DecisionCallState::NotSent
    );
    assert_eq!(reservations.load(Ordering::SeqCst), 1);
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies.first().unwrap(), bodies.last().unwrap());
    assert_eq!(
        drain(&mut calls)
            .iter()
            .filter(|call| call.verb == Verb::DurableTaskDecisionRecord)
            .count(),
        2
    );
}

#[tokio::test]
async fn mismatched_dispatch_identity_never_creates_a_receipt_or_progress() {
    let (plane, mut calls) = plane(|call| {
        assert_eq!(call.verb, Verb::DurableTaskDecisionReserve);
        let mut value = dispatch("typesafe", "goal");
        *value.pointer_mut("/dispatch/request/call_id").unwrap() = serde_json::json!(RUN_ID);
        json(&value)
    });
    let host = Host::new();
    let run = Uuid7::parse(RUN_ID).unwrap();
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    assert!(matches!(
        verbs.durable_task_decision(input()).await,
        Err(Unanswered::Unreachable)
    ));
    assert_eq!(drain(&mut calls).len(), 1);
    assert_eq!(drain(&mut calls).len(), 0);
}

fn failed_dispatch(api: &str, purpose: &str, fault: &str) -> serde_json::Value {
    let mut reservation = dispatch(api, purpose);
    match fault {
        "expired" => {
            *reservation.pointer_mut("/dispatch/expires_at").unwrap() =
                serde_json::json!(af_core::clock::now());
        }
        "profile" => {
            *reservation
                .pointer_mut("/dispatch/assignment/profile/revision")
                .unwrap() = serde_json::json!("");
        }
        "request" => {
            *reservation
                .pointer_mut("/dispatch/request/questions")
                .unwrap() = serde_json::json!([]);
        }
        "endpoint" => {
            *reservation
                .pointer_mut("/dispatch/assignment/profile/endpoint")
                .unwrap() = serde_json::json!("http://decision.invalid");
        }
        _ => {}
    }
    reservation
}

fn assert_preflight_requests(requests: &[crate::client::Call], api: &str, purpose: &str) {
    let authorities: Vec<_> = requests
        .iter()
        .filter(|call| call.verb != Verb::Progress)
        .map(|call| call.verb)
        .collect();
    assert_eq!(
        authorities,
        [
            Verb::DurableTaskDecisionReserve,
            Verb::DurableTaskDecisionRecord
        ]
    );
    let progress: Vec<serde_json::Value> = requests
        .iter()
        .filter(|call| call.verb == Verb::Progress)
        .map(|call| serde_json::from_slice(call.body.as_ref().unwrap()).unwrap())
        .collect();
    assert_eq!(
        *progress
            .first()
            .unwrap()
            .pointer("/frames/0/durable_task_decision_started/provider")
            .unwrap(),
        api
    );
    assert_eq!(
        *progress
            .first()
            .unwrap()
            .pointer("/frames/0/durable_task_decision_started/operation")
            .unwrap(),
        purpose
    );
    assert_eq!(
        *progress
            .get(1)
            .and_then(|frame| frame.pointer("/frames/0/durable_task_decision_completed/phase"))
            .unwrap(),
        "unavailable"
    );
}

fn receipt_retries(
    count: Arc<AtomicUsize>,
    saved: Arc<Mutex<Vec<bytes::Bytes>>>,
) -> impl Fn(&crate::client::Call) -> Answer + Send + Sync {
    move |call| match call.verb {
        Verb::DurableTaskDecisionReserve => {
            count.fetch_add(1, Ordering::SeqCst);
            json(&dispatch("typesafe", "goal"))
        }
        Verb::DurableTaskDecisionRecord => {
            let mut bodies = saved.lock().unwrap();
            bodies.push(call.body.clone().unwrap());
            if bodies.len() == 1 {
                Answer::Fail(crate::error::unavailable(call.verb, 503))
            } else {
                json(&acknowledged())
            }
        }
        Verb::Progress => json(&serde_json::json!({})),
        _ => Answer::Fail(crate::error::config("unexpected decision request")),
    }
}

#[tokio::test]
async fn a_provider_the_egress_guard_refuses_is_receipted_unknown_and_never_retried() {
    let reservations = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&reservations);
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let saved = Arc::clone(&receipts);
    let (plane, _calls) = plane(move |call| match call.verb {
        Verb::DurableTaskDecisionReserve => {
            count.fetch_add(1, Ordering::SeqCst);
            let mut reservation = dispatch("typesafe", "goal");
            // A name that resolves only to loopback: the guard refuses it after
            // preflight, so the call may have left and its outcome is unknown.
            *reservation
                .pointer_mut("/dispatch/assignment/profile/endpoint")
                .unwrap() = serde_json::json!("https://localhost:1/v1");
            json(&reservation)
        }
        Verb::DurableTaskDecisionRecord => {
            let receipt: serde_json::Value =
                serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
            saved.lock().unwrap().push(receipt);
            json(
                &serde_json::json!({"call_id":CALL,"state":"unknown","replayed":false,
                "disposition":"unusable","charged_nanos":"0"}),
            )
        }
        Verb::Progress => json(&serde_json::json!({})),
        _ => Answer::Fail(crate::error::config("unexpected decision request")),
    });
    let host = Host::new();
    let run = Uuid7::parse(RUN_ID).unwrap();
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );

    let result = verbs.durable_task_decision(input()).await.unwrap();

    assert_eq!(result.state, DecisionCallState::Unknown);
    assert!(result.recorded.is_none());
    assert_eq!(reservations.load(Ordering::SeqCst), 1, "no retry");
    let receipts = receipts.lock().unwrap();
    assert_eq!(receipts.len(), 1);
    let receipt = receipts.first().unwrap();
    assert_eq!(*receipt.pointer("/receipt/outcome").unwrap(), "unknown");
    assert_eq!(
        *receipt.pointer("/receipt/cause/reason").unwrap(),
        "transport"
    );
}
