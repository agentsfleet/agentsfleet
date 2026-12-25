//! The three provider wires against a fake provider on a real socket, driven
//! by the real loop: a tool turn each, bounded retry, the key kept to its one
//! header, `web_search` as a function, and a stream cut before its turn
//! ended, opened again within the same bound. How a turn ends is `ends`; which
//! host it reaches is `hosts`; one turn read below the loop is `turns`; an
//! image a tool read riding the next turn is `images`.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test target: a failed precondition should fail the test loudly"
)]

mod support;

mod caching;
mod ends;
mod hosts;
mod images;
mod limits;
mod limits_flow;
mod logging;
mod native;
mod privacy;
mod refit;
mod retries;
mod search;
mod turns;

use std::sync::Arc;
use std::time::{Duration, Instant};

use af_core::test_util::trace::Capture;
use af_egress::testing::RecordingTransport;
use af_providers::observe::labels::{Provider, RetryReason};
use af_wire::report::FailureClass;
use af_wire::tool_trace::ToolCallStatus;
use afr_agent::ResultOutcome;
use afr_telemetry::labels::TurnOutcome;
use afr_telemetry::testing::{Recorded, Tally, scoped};
use afr_tools::Catalog;
use afr_tools::catalog::{BROWSER, PUBLISHED, UPDATE_PLAN};
use guffbolt::tools::browser::{Action, Browser, BrowserFuture, Snapshot};
use serde_json::json;

use self::support::wires::{CACHED_TOKENS, PROMPT_TOKENS, Wire};
use self::support::{Fake, RUN_ID, Reply, engine, engine_hosting, payload, run, run_with_browser};

/// The answer every scripted run ends on.
const ANSWER: &str = "It is 4.";
/// The call id every scripted call carries.
const CALL_ID: &str = "call-1";
/// The wait the fake's 429 asks for, as the header spells it.
const RETRY_AFTER: &str = "1";
/// Sends of one opening, the first included.
const SENDS: usize = 5;
/// Openings of one turn, the first included.
const OPENINGS: usize = 6;

#[tokio::test]
async fn test_each_provider_drives_a_tool_turn() {
    for wire in Wire::ALL {
        let arguments = json!({"expression": "2+2"});
        let mut fake = Fake::serve(vec![
            wire.call(CALL_ID, UPDATE_PLAN.name(), &arguments),
            wire.answer(ANSWER),
        ])
        .await;
        let provider = wire.provider();
        let held = payload(&provider, &[UPDATE_PLAN.name()], "what is 2+2?");

        let (output, _frames) = run(&engine(&fake), &held).await;

        assert!(
            matches!(output.result.outcome, ResultOutcome::Completed(_)),
            "{wire:?}: {:?}",
            output.result.outcome
        );
        assert_eq!(output.result.content, ANSWER, "{wire:?}");
        let trace = output.trace.unwrap();
        assert_eq!(trace.calls.len(), 1, "{wire:?}");
        assert_eq!(trace.calls[0].status, ToolCallStatus::Succeeded, "{wire:?}");
        let seen = fake.seen();
        assert_eq!(seen.len(), 2, "{wire:?}: one request per turn");
        assert!(
            seen.iter().all(|request| request.path == wire.path()),
            "{wire:?}"
        );
        assert_eq!(
            wire.results(&seen[1].body),
            [UPDATE_PLAN.name()],
            "{wire:?}: the call's result goes back in the wire's own shape"
        );
        assert_eq!(
            (
                output.result.input_tokens,
                output.result.cached_input_tokens
            ),
            (2 * (PROMPT_TOKENS - CACHED_TOKENS), 2 * CACHED_TOKENS),
            "{wire:?}: two turns, the cache reads counted once and apart"
        );
    }
}

#[tokio::test]
async fn test_provider_retry_honours_retry_after() {
    let capture = Capture::install();
    let wire = Wire::Messages;
    let mut fake = Fake::serve(vec![
        Reply::Status {
            status: 429,
            retry_after: Some(RETRY_AFTER),
        },
        wire.answer(ANSWER),
    ])
    .await;
    let provider = wire.provider();
    let held = payload(&provider, &[], "hello");
    let (tally, recorded) = Tally::new();
    let started = Instant::now();

    let (output, _frames) = scoped(tally, run(&engine(&fake), &held)).await;

    let asked = Duration::from_secs(RETRY_AFTER.parse().unwrap());
    assert!(started.elapsed() >= asked, "the wait was honoured");
    assert_eq!(output.result.content, ANSWER);
    assert_eq!(fake.seen().len(), 2);
    let retried = capture.only("provider_retry");
    assert_eq!(retried.level, tracing::Level::WARN);
    assert_eq!(retried.field("status"), Some("429"));
    assert_eq!(retried.field("attempt"), Some("1"));
    let asked_ms = asked.as_millis().to_string();
    assert_eq!(retried.field("wait_ms"), Some(asked_ms.as_str()));
    assert_eq!(retried.field("run_id"), Some(RUN_ID));
    assert_eq!(retried.field("provider"), Some("anthropic"));
    let label = Provider::of(&provider);
    assert_eq!(label.as_str(), "anthropic");
    let recorded: Vec<Recorded> = recorded.try_iter().collect();
    assert_eq!(
        retries::all_retries(&recorded),
        [&Recorded::Retry(label, RetryReason::RateLimited)]
    );
    assert_eq!(
        retries::turns(&recorded, label, TurnOutcome::Completed),
        1,
        "{recorded:?}"
    );
}

#[tokio::test]
async fn a_refusal_ends_the_run_on_its_first_answer_naming_the_status() {
    let mut fake = Fake::serve(vec![Reply::Status {
        status: 401,
        retry_after: None,
    }])
    .await;
    let held = payload(&Wire::Responses.provider(), &[], "hello");

    let (output, _frames) = run(&engine(&fake), &held).await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a refused turn fails the run");
    };
    assert_eq!(failure.class, None, "the fleet's error carries no reason");
    assert!(failure.detail.contains("401"), "{}", failure.detail);
    assert_eq!(fake.seen().len(), 1, "a 4xx is never retried");
}

#[tokio::test]
async fn a_fault_is_retried_to_its_last_send_and_then_ends_naming_its_status() {
    let fault = Reply::Status {
        status: 503,
        retry_after: Some("0"),
    };
    let mut fake = Fake::serve(vec![fault; SENDS]).await;
    let held = payload(&Wire::Chat.provider(), &[], "hello");

    let (output, _frames) = run(&engine(&fake), &held).await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("an unanswered turn fails the run");
    };
    assert!(failure.detail.contains("503"), "{}", failure.detail);
    assert_eq!(fake.seen().len(), SENDS, "no send past the ceiling");
}

/// Anthropic's Messages API refuses a whole request when one function tool's
/// `input_schema` names no type (`tools.N.custom.input_schema.type: Field
/// required`). A tool that takes untyped arguments generates `{}`, so every
/// offered function tool must name the object type.
#[tokio::test]
async fn every_published_tool_is_offered_to_messages_as_an_object_schema() {
    let mut fake = Fake::serve(vec![Wire::Messages.answer(ANSWER)]).await;
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = engine_hosting(&fake, Catalog::hosted(Arc::new(transport)));
    let names: Vec<&str> = PUBLISHED.iter().map(|entry| entry.name()).collect();
    let held = payload(&Wire::Messages.provider(), &names, "search");

    let _ = run_with_browser(&engine, &held, None, &SchemaBrowser).await;

    let body = &fake.seen()[0].body;
    // A request offering nothing fails the next assertion, which wants the
    // browser among the offered tools.
    let none = Vec::new();
    let tools = body["tools"].as_array().unwrap_or(&none);
    let label = |tool: &serde_json::Value| tool["name"].as_str().map(str::to_owned);
    let offered: Vec<String> = tools.iter().filter_map(label).collect();
    assert!(
        offered.iter().any(|name| name == BROWSER.name()),
        "{offered:?}"
    );
    let untyped: Vec<String> = tools
        .iter()
        .filter(|tool| {
            tool.get("input_schema")
                .is_some_and(|schema| schema["type"] != "object")
        })
        .filter_map(label)
        .collect();
    assert!(untyped.is_empty(), "{untyped:?}");
}

/// The provider only sees offers in this test. Any execution fails the test.
#[derive(Debug)]
struct SchemaBrowser;

impl Browser for SchemaBrowser {
    fn open<'a>(&'a self, _url: &'a str) -> BrowserFuture<'a, Snapshot> {
        unreachable!("no browser call is scripted")
    }

    fn act(&self, _action: Action) -> BrowserFuture<'_, Snapshot> {
        unreachable!("no browser action is scripted")
    }

    fn screenshot(&self) -> BrowserFuture<'_, bytes::Bytes> {
        unreachable!("no screenshot is scripted")
    }
}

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
