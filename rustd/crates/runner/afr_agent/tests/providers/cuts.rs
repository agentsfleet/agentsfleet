//! A stream cut before its turn ended, or overloaded in the middle of it.

use af_providers::observe::labels::{Provider, RetryReason};
use af_wire::report::FailureClass;
use afr_agent::ResultOutcome;
use afr_telemetry::labels::TurnOutcome;
use afr_telemetry::testing::{Recorded, Tally, scoped};

use super::support::wires::Wire;
use super::support::{Fake, Reply, engine, payload, run};
use super::{ANSWER, OPENINGS, retries};

#[tokio::test]
async fn a_stream_cut_before_its_turn_ended_is_opened_again_then_a_lost_connection() {
    for wire in Wire::ALL {
        let Reply::Stream(mut events) = wire.answer(ANSWER) else {
            panic!("an answer streams");
        };
        // Responses opens on an empty frame; the other wires start with text.
        let silent = match wire {
            Wire::Responses => 1,
            Wire::Messages | Wire::Chat => 0,
        };
        events.truncate(silent);
        let cut = Reply::Stream(events);
        let mut fake = Fake::serve(vec![cut; OPENINGS]).await;
        let provider = wire.provider();
        let held = payload(&provider, &[], "hello");
        let (tally, recorded) = Tally::new();

        let (output, _frames) = scoped(tally, run(&engine(&fake), &held)).await;

        let ResultOutcome::Failed(failure) = output.result.outcome else {
            panic!("{wire:?}: a cut turn is no answer");
        };
        assert_eq!(failure.class, Some(FailureClass::TransportLoss), "{wire:?}");
        assert_eq!(
            fake.seen().len(),
            OPENINGS,
            "{wire:?}: nothing showed, so it reopened"
        );
        let label = Provider::of(&provider);
        let recorded: Vec<Recorded> = recorded.try_iter().collect();
        assert_eq!(
            retries::retries(&recorded, label, RetryReason::StreamReopened),
            OPENINGS - 1,
            "{wire:?}: every send after the first is one reopening: {recorded:?}"
        );
        assert!(
            retries::turns(&recorded, label, TurnOutcome::Failed) >= 1,
            "{wire:?}: {recorded:?}"
        );
    }
}

// Its text already went out live; a second pass would show it twice.
#[tokio::test]
async fn a_stream_cut_after_its_text_showed_is_lost_without_opening_again() {
    let wire = Wire::Chat;
    let Reply::Stream(mut events) = wire.answer(ANSWER) else {
        panic!("an answer streams");
    };
    events.truncate(1);
    let mut fake = Fake::serve(vec![Reply::Stream(events), wire.answer(ANSWER)]).await;
    let held = payload(&wire.provider(), &[], "hello");

    let (output, _frames) = run(&engine(&fake), &held).await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a cut turn is no answer");
    };
    assert_eq!(
        failure.class,
        Some(FailureClass::TransportLoss),
        "{}",
        failure.detail
    );
    assert_eq!(fake.seen().len(), 1);
}

#[tokio::test]
async fn a_cut_turn_that_ends_whole_on_its_second_opening_answers() {
    let wire = Wire::Messages;
    let Reply::Stream(mut cut) = wire.answer(ANSWER) else {
        panic!("an answer streams");
    };
    cut.clear();
    let mut fake = Fake::serve(vec![Reply::Stream(cut), wire.answer(ANSWER)]).await;
    let held = payload(&wire.provider(), &[], "hello");

    let (output, _frames) = run(&engine(&fake), &held).await;

    assert_eq!(output.result.content, ANSWER);
    assert_eq!(fake.seen().len(), 2);
}

#[tokio::test]
async fn a_provider_that_stays_overloaded_mid_stream_ends_the_turn_as_a_transport_loss() {
    let error = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"busy\"}}\n\n";
    let overloaded = Reply::Stream(vec![error.to_owned()]);
    let mut fake = Fake::serve(vec![overloaded; OPENINGS]).await;
    let held = payload(&Wire::Messages.provider(), &[], "hello");

    let (output, _frames) = run(&engine(&fake), &held).await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("an ended turn is no answer");
    };
    assert_eq!(
        failure.class,
        Some(FailureClass::TransportLoss),
        "{}",
        failure.detail
    );
    assert!(
        failure.detail.ends_with("overloaded_error"),
        "{}",
        failure.detail
    );
    assert_eq!(
        fake.seen().len(),
        OPENINGS,
        "each opening met the same overload"
    );
}
