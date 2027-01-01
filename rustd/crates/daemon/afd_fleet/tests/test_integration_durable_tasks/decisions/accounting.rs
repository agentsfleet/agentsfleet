//! Uncertainty retains credit; a late known result accounts exactly once.

use af_core::error_code;
use af_wire::durable_task::{
    DecisionCallState, DecisionNotSentCause, DecisionReceipt, DecisionReceiptInput,
    DecisionReservationInput, DecisionRetryDelay, DecisionUnavailableCause,
};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use serde_json::{Value, json};

use super::{
    super::fixture::{Case, exercise, id},
    fixture::{Decisions, known, request},
};

#[tokio::test]
async fn a_physical_timeout_cannot_turn_into_retry_evidence_or_free_usage() {
    exercise(uncertain).await;
}

async fn uncertain(case: &Case) {
    let fixture = Decisions::create(case).await;
    let input = fixture.call_input().await;
    let (_, body) = fixture.reserve(&input).await;
    let call = body
        .get("call_id")
        .and_then(Value::as_str)
        .expect("native call");
    let unknown = DecisionReceipt::Unknown {
        cause: DecisionUnavailableCause::Timeout,
    };
    let recorded = fixture.record(call, unknown.clone()).await;
    assert_eq!(
        (recorded.state, recorded.charged_nanos, recorded.usage),
        (DecisionCallState::Unknown, None, None)
    );
    assert!(fixture.record(call, unknown).await.replayed);
    assert_eq!(fixture.counts().await, (1, 1, 0));
    immutable_uncertainty(&fixture, &input, call).await;
    let receipt = known(&request(&body));
    let known = fixture.record(call, receipt.clone()).await;
    assert_eq!(
        (known.state, known.charged_nanos.as_deref()),
        (DecisionCallState::Known, Some("3"))
    );
    assert!(fixture.record(call, receipt).await.replayed);
    assert_eq!(fixture.counts().await, (1, 1, 1));
    fixture
        .model
        .finish()
        .await
        .expect("decision model fixture lifecycle");
}

async fn immutable_uncertainty(
    fixture: &Decisions<'_>,
    input: &garde::Valid<DecisionReservationInput>,
    call: &str,
) {
    for receipt in [
        DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Build,
        },
        DecisionReceipt::Unknown {
            cause: DecisionUnavailableCause::ProviderStatus {
                status: 429,
                retry_delay: DecisionRetryDelay::Unspecified,
            },
        },
    ] {
        let input = garde::Unvalidated::new(DecisionReceiptInput {
            fencing_token: fixture.case.run().fencing_token,
            receipt,
        })
        .validate()
        .expect("bounded conflicting evidence");
        let fault = fixture
            .tasks
            .record_decision(fixture.case.run(), &id(call), &input)
            .await
            .expect_err("first uncertainty is immutable");
        assert_eq!(fault.code(), error_code::DURABLE_TASK_REPLAY_CONFLICT);
    }
    let mut retry = (**input).clone();
    retry.operation_id = afd_db::test_util::mint_id().into();
    retry.retry_of = Some(call.to_owned());
    let retry = garde::Unvalidated::new(retry)
        .validate()
        .expect("bounded requested retry");
    let fault = fixture
        .tasks
        .reserve_decision(fixture.case.run(), &retry)
        .await
        .expect_err("timeout is not throttling proof");
    assert_eq!(fault.code(), error_code::DURABLE_TASK_DECISION_UNAVAILABLE);
    assert_eq!(fixture.counts().await, (1, 1, 0));
}

// Value: protects=a check its provider throttles is sent five times under one
// quote and deadline, and never a sixth; fails_when=a second retry is refused,
// or the count never ends; seam=the reservation over a real database.
#[tokio::test]
async fn a_throttled_check_keeps_its_request_quote_and_deadline_for_five_sends() {
    exercise(throttled).await;
}

// Value: protects=transient dropped connections (Transport) and HTTP 408 are
// retryable end-to-end as documented by runner retry policy; fails_when=daemon
// attempt resolution rejects Transport or 408 with DecisionUnavailable;
// seam=reserve_decision retry_of against real Postgres.
#[tokio::test]
async fn a_transport_drop_and_408_retry_under_the_same_assessment() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let input = fixture.call_input().await;
        let (_, initial) = fixture.reserve(&input).await;
        fixture
            .record(
                call_id(&initial),
                DecisionReceipt::Unknown {
                    cause: DecisionUnavailableCause::Transport,
                },
            )
            .await;
        let (issued_after_drop, second) = fixture.reserve(&retry_of(&input, &initial)).await;
        assert!(issued_after_drop);
        same_assessment(&initial, &second, 1);

        fixture
            .record(
                call_id(&second),
                DecisionReceipt::Unknown {
                    cause: DecisionUnavailableCause::ProviderStatus {
                        status: 408,
                        retry_delay: DecisionRetryDelay::Unspecified,
                    },
                },
            )
            .await;
        let (issued_after_408, third) = fixture.reserve(&retry_of(&input, &second)).await;
        assert!(issued_after_408);
        same_assessment(&initial, &third, 2);
        fixture
            .record(call_id(&third), known(&request(&third)))
            .await;
        assert_eq!(fixture.counts().await, (3, 3, 1));
        fixture
            .model
            .finish()
            .await
            .expect("decision model fixture lifecycle");
    })
    .await;
}

async fn throttled(case: &Case) {
    let fixture = Decisions::create(case).await;
    let input = fixture.call_input().await;
    let (_, initial) = fixture.reserve(&input).await;
    let mut last = initial.clone();
    for attempt in 1..5 {
        throttle(&fixture, &last).await;
        let retry = retry_of(&input, &last);
        let (issued, next) = fixture.reserve(&retry).await;
        assert!(issued, "send {attempt}");
        same_assessment(&initial, &next, attempt);
        assert!(
            !fixture.reserve(&retry).await.0,
            "a physical key is not replayed"
        );
        last = next;
    }
    assert_eq!(fixture.counts().await, (5, 5, 0));
    throttle(&fixture, &last).await;
    let sixth = fixture
        .tasks
        .reserve_decision(fixture.case.run(), &retry_of(&input, &last))
        .await
        .expect_err("five sends are the most");
    assert_eq!(sixth.code(), error_code::DURABLE_TASK_REPLAY_CONFLICT);
    fixture.record(call_id(&last), known(&request(&last))).await;
    assert_eq!(fixture.counts().await, (5, 5, 1));
    fixture
        .model
        .finish()
        .await
        .expect("decision model fixture lifecycle");
}

fn call_id(reserved: &Value) -> &str {
    reserved
        .get("call_id")
        .and_then(Value::as_str)
        .expect("native call")
}

/// Records that `reserved`'s provider asked for slower traffic.
async fn throttle(fixture: &Decisions<'_>, reserved: &Value) {
    let cause = DecisionUnavailableCause::ProviderStatus {
        status: 529,
        retry_delay: DecisionRetryDelay::Unspecified,
    };
    let receipt = DecisionReceipt::Unknown { cause };
    fixture.record(call_id(reserved), receipt).await;
}

fn retry_of(
    input: &garde::Valid<DecisionReservationInput>,
    reserved: &Value,
) -> garde::Valid<DecisionReservationInput> {
    let mut retry = (**input).clone();
    retry.operation_id = afd_db::test_util::mint_id().into();
    retry.retry_of = Some(call_id(reserved).to_owned());
    garde::Unvalidated::new(retry)
        .validate()
        .expect("permitted retry shape")
}

fn same_assessment(initial: &Value, second: &Value, attempt: u8) {
    assert_eq!(
        second.pointer("/dispatch/expires_at"),
        initial.pointer("/dispatch/expires_at")
    );
    assert_eq!(
        second.pointer("/dispatch/assessment_id"),
        initial.pointer("/dispatch/assessment_id")
    );
    assert_eq!(second.pointer("/dispatch/attempt"), Some(&json!(attempt)));
    let first_request = request(initial);
    let mut second_request = request(second);
    assert_ne!(second_request.call_id, first_request.call_id);
    second_request.call_id.clone_from(&first_request.call_id);
    assert_eq!(second_request, first_request);
}
