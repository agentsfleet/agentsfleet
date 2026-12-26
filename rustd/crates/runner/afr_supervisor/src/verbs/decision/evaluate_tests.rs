//! End-to-end unit coverage for `FencedVerbs::evaluate_with`, `dispatch_with`, and `execute_call`.

use std::borrow::Cow;
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use af_core::id::Uuid7;
use af_wire::decision::{
    DecisionApi, DecisionAssignment, DecisionCapabilities, DecisionOutcome, DecisionProfile,
    DecisionRequest, DecisionResult, DecisionThreshold, GoalDecisionPolicy,
};
use af_wire::durable_task::{
    DecisionAssessment, DecisionCallState, DecisionDispatch, DecisionReceipt,
    DecisionReceiptResult, DecisionRecordDisposition, DecisionReservationInput,
    DecisionReservationResult, DecisionRetryDelay, DecisionUnavailableCause,
};
use tokio_util::sync::CancellationToken;

use super::{FencedVerbs, PendingDecisions};
use crate::client::Verb;
use crate::test_support::{Behaviour, FakeAgent, FakeEngine, Rig, daemon, json};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const RUN_ID: &str = "019f0000-0000-7000-8000-000000000001";
const CALL_A: &str = "019f0000-0000-7000-8000-000000000010";
const CALL_B: &str = "019f0000-0000-7000-8000-000000000011";
const OP_ID: &str = "019f0000-0000-7000-8000-000000000020";
const TURN_ID: &str = "019f0000-0000-7000-8000-000000000030";

fn sample_request(call_id: &str) -> TestResult<garde::Valid<DecisionRequest>> {
    let request: DecisionRequest = serde_json::from_value(serde_json::json!({
        "call_id": call_id,
        "purpose": "goal",
        "state": {
            "accepted_request": "Verify decision evaluation",
            "durable_task": { "durable_task_id": RUN_ID },
            "source_turn_id": TURN_ID
        },
        "questions": [{
            "name": "matches",
            "question": {
                "type": "noul",
                "instructions": "Does it match?",
                "criteria": { "true": "yes", "false": "no" }
            }
        }]
    }))?;
    Ok(garde::Unvalidated::new(request).validate()?)
}

pub(super) fn sample_profile(endpoint: String) -> DecisionProfile {
    DecisionProfile {
        model_id: RUN_ID.to_owned(),
        revision: "reviewed".to_owned(),
        api: DecisionApi::Typesafe,
        endpoint,
        model: "fixture-model".to_owned(),
        capabilities: DecisionCapabilities {
            noul: true,
            choice: true,
            score: true,
        },
        input_max_bytes: 24576,
    }
}

fn sample_dispatch(
    request_call_id: &str,
    attempt: u8,
    expires_at: jiff::Timestamp,
) -> TestResult<DecisionDispatch<'static>> {
    let threshold = DecisionThreshold {
        probability_bps: 7000,
        confidence_bps: 7000,
    };
    Ok(DecisionDispatch {
        assessment_id: RUN_ID.to_owned(),
        attempt,
        expires_at,
        api_key: Cow::Borrowed("fixture-key"),
        assignment: DecisionAssignment {
            revision_id: RUN_ID.to_owned(),
            profile: sample_profile("https://127.0.0.1:1/v1/systemone".to_owned()),
            goal: GoalDecisionPolicy {
                questions_revision: "dt-goal-v1".to_owned(),
                statement_min_bps: 7000,
                continue_action: threshold,
                wait: threshold,
            },
        },
        request: sample_request(request_call_id)?.into_inner(),
    })
}

fn sample_input() -> DecisionReservationInput {
    DecisionReservationInput {
        operation_id: OP_ID.to_owned(),
        fencing_token: 1,
        source_turn_id: TURN_ID.to_owned(),
        assessment: DecisionAssessment::Goal {
            action_group_id: RUN_ID.to_owned(),
        },
        durable_task: None,
        retry_of: None,
        evidence: serde_json::json!({"ok": true}),
    }
}

fn known_provider_receipt() -> DecisionReceipt {
    DecisionReceipt::Provider {
        result: DecisionResult {
            reported_model: Some("fixture-model".to_owned()),
            usage: None,
            result: DecisionOutcome::Refused,
        },
    }
}

fn throttled_receipt(milliseconds: u32) -> DecisionReceipt {
    DecisionReceipt::Unknown {
        cause: DecisionUnavailableCause::ProviderStatus {
            status: 429,
            retry_delay: DecisionRetryDelay::WithinBudget { milliseconds },
        },
    }
}

fn rig_with_dispatch(
    call_id: &'static str,
    request_call_id: &'static str,
    ttl: Duration,
    state: DecisionCallState,
) -> Rig {
    Rig::new(
        daemon(move |call| match call.verb {
            Verb::DurableTaskDecisionReserve => {
                let expires = af_core::clock::after(af_core::clock::now(), ttl);
                let dispatch = sample_dispatch(request_call_id, 0, expires).ok()?;
                Some(json(&DecisionReservationResult::Dispatch {
                    call_id: call_id.to_owned(),
                    dispatch: Box::new(dispatch),
                }))
            }
            Verb::DurableTaskDecisionRecord => Some(json(&DecisionReceiptResult {
                call_id: call_id.to_owned(),
                state,
                replayed: false,
                disposition: DecisionRecordDisposition::Unusable,
                usage: None,
                charged_nanos: None,
            })),
            _ => None,
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    )
}

fn verbs_for<'a>(
    rig: &'a Rig,
    run_id: &'a Uuid7,
    stop: &'a CancellationToken,
    pending: &'a PendingDecisions,
) -> FencedVerbs<'a> {
    FencedVerbs::new(
        &rig.lessee.plane,
        run_id,
        1,
        &rig.lessee.halt,
        stop,
        pending,
    )
}

#[tokio::test]
async fn evaluate_with_covers_retry_success_expired_cancelled_and_call_id_mismatch() -> TestResult {
    let run_id = Uuid7::parse(RUN_ID)?;

    // Case 1: Attempt 0 throttles (0ms), retries to attempt 1 which records Known Provider result.
    let reserves = Arc::new(AtomicUsize::new(0));
    let records = Arc::new(AtomicUsize::new(0));
    let (reserve_hits, record_hits) = (Arc::clone(&reserves), Arc::clone(&records));
    let rig = Rig::new(
        daemon(move |call| match call.verb {
            Verb::DurableTaskDecisionReserve => {
                let n = reserve_hits.fetch_add(1, Ordering::SeqCst);
                let call_id = if n == 0 { CALL_A } else { CALL_B };
                let expires = af_core::clock::after(af_core::clock::now(), Duration::from_secs(10));
                let dispatch =
                    sample_dispatch(call_id, u8::try_from(n).unwrap_or(1), expires).ok()?;
                Some(json(&DecisionReservationResult::Dispatch {
                    call_id: call_id.to_owned(),
                    dispatch: Box::new(dispatch),
                }))
            }
            Verb::DurableTaskDecisionRecord => {
                let n = record_hits.fetch_add(1, Ordering::SeqCst);
                let (call_id, state) = if n == 0 {
                    (CALL_A, DecisionCallState::Unknown)
                } else {
                    (CALL_B, DecisionCallState::Known)
                };
                Some(json(&DecisionReceiptResult {
                    call_id: call_id.to_owned(),
                    state,
                    replayed: false,
                    disposition: DecisionRecordDisposition::Current,
                    usage: None,
                    charged_nanos: None,
                }))
            }
            _ => None,
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );
    let stop = CancellationToken::new();
    let pending = PendingDecisions::default();
    let eval = verbs_for(&rig, &run_id, &stop, &pending)
        .evaluate_with(sample_input(), async |dispatch, _, _| {
            if dispatch.attempt == 0 {
                throttled_receipt(0)
            } else {
                known_provider_receipt()
            }
        })
        .await?;
    assert_eq!(eval.state, DecisionCallState::Known);
    assert!(eval.recorded.is_some());
    assert_eq!(reserves.load(Ordering::SeqCst), 2);

    // Case 2: Retry delay exceeds remaining logical deadline -> returns immediately without retry.
    let rig_exp = rig_with_dispatch(
        CALL_A,
        CALL_A,
        Duration::from_millis(50),
        DecisionCallState::Unknown,
    );
    let no_room = verbs_for(&rig_exp, &run_id, &stop, &pending)
        .evaluate_with(sample_input(), async |_, _, _| throttled_receipt(5_000))
        .await?;
    assert_eq!(no_room.state, DecisionCallState::Unknown);

    // Case 3: Stop cancels during retry sleep -> returns immediately without retry.
    let stop_cancel = CancellationToken::new();
    let cancel_in_flight = stop_cancel.clone();
    let rig_cancel = rig_with_dispatch(
        CALL_A,
        CALL_A,
        Duration::from_secs(30),
        DecisionCallState::Unknown,
    );
    let cancelled = verbs_for(&rig_cancel, &run_id, &stop_cancel, &pending)
        .evaluate_with(sample_input(), |_, _, _| {
            let tok = cancel_in_flight.clone();
            async move {
                tok.cancel();
                throttled_receipt(10_000)
            }
        })
        .await?;
    assert_eq!(cancelled.state, DecisionCallState::Unknown);

    // Case 4: Mismatched call_id in dispatch request -> Config error.
    let rig_mismatch = rig_with_dispatch(
        CALL_A,
        CALL_B,
        Duration::from_secs(10),
        DecisionCallState::Known,
    );
    let mismatch = verbs_for(&rig_mismatch, &run_id, &stop, &pending)
        .evaluate_with(sample_input(), async |_, _, _| known_provider_receipt())
        .await;
    assert!(mismatch.err().is_some());

    Ok(())
}

// Value: protects=a check its provider keeps throttling is sent five times and
// no more; fails_when=the retry stops at two sends, or never stops; seam=the
// reservation, dispatch and receipt round of every send.
#[tokio::test]
async fn a_throttled_check_is_sent_five_times_each_naming_the_call_it_retries() -> TestResult {
    let run_id = Uuid7::parse(RUN_ID)?;
    let retried = Arc::new(Mutex::new(Vec::new()));
    let reserved = Arc::clone(&retried);
    let recorded = AtomicUsize::new(0);
    let call_id = |send: usize| format!("019f0000-0000-7000-8000-0000000001{send:02}");
    let rig = Rig::new(
        daemon(move |call| match call.verb {
            Verb::DurableTaskDecisionReserve => {
                let input: DecisionReservationInput =
                    serde_json::from_slice(call.body.as_ref()?).ok()?;
                let mut reserved = reserved.lock().ok()?;
                let send = reserved.len();
                reserved.push(input.retry_of);
                let expires = af_core::clock::after(af_core::clock::now(), Duration::from_mins(5));
                let attempt = u8::try_from(send).ok()?;
                let dispatch = sample_dispatch(&call_id(send), attempt, expires).ok()?;
                Some(json(&DecisionReservationResult::Dispatch {
                    call_id: call_id(send),
                    dispatch: Box::new(dispatch),
                }))
            }
            Verb::DurableTaskDecisionRecord => Some(json(&DecisionReceiptResult {
                call_id: call_id(recorded.fetch_add(1, Ordering::SeqCst)),
                state: DecisionCallState::Unknown,
                replayed: false,
                disposition: DecisionRecordDisposition::Unusable,
                usage: None,
                charged_nanos: None,
            })),
            _ => None,
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );
    let (stop, pending) = (CancellationToken::new(), PendingDecisions::default());

    let evaluated = verbs_for(&rig, &run_id, &stop, &pending)
        .evaluate_with(sample_input(), async |_, _, _| throttled_receipt(0))
        .await?;

    assert_eq!(evaluated.state, DecisionCallState::Unknown);
    let named = std::iter::once(None).chain((0..4).map(|send| Some(call_id(send))));
    let retried = retried.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(*retried, named.collect::<Vec<_>>());
    Ok(())
}
