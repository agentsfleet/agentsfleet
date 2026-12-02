#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::time::Duration;

use crate::ResultOutcome;
use af_egress::testing::CountingMint;
use af_wire::activity::ActivityFrame;
use af_wire::run::RunPayload;
use af_wire::tool_trace::ToolCallStatus;
use afr_tools::catalog::{HTTP_REQUEST, UPDATE_PLAN};
use afr_tools::{Catalog, CatalogTool};
use guffbolt::Message;
use tokio_util::sync::CancellationToken;

use super::Loop;
use super::finish::DETAIL_STOPPED;
use crate::engine::{AgentEngine, AgentRun, Meter, RunOutput};
use crate::fixture::{Canned, Frames, Script, call, payload, say, unbounded};
use crate::testing::Discard;

/// A loop hosting `tools`, every run driven by `script`.
pub(crate) fn engine(tools: Vec<Box<CatalogTool>>, script: &Script) -> Loop {
    Loop::new(Catalog::new(tools), script.replay())
}

/// Runs `run` on `engine` until it ends or `stop` is cancelled.
pub(crate) async fn drive(
    engine: &Loop,
    run: &RunPayload<'_>,
    stop: &CancellationToken,
) -> (RunOutput, Vec<ActivityFrame<'static>>) {
    drive_with_memory(engine, run, afr_memory::Seed::default(), stop).await
}

/// Runs `run`, whose memory load is `memory`, on `engine` until it ends or
/// `stop` is cancelled.
pub(crate) async fn drive_with_memory(
    engine: &Loop,
    run: &RunPayload<'_>,
    memory: afr_memory::Seed<'_>,
    stop: &CancellationToken,
) -> (RunOutput, Vec<ActivityFrame<'static>>) {
    let frames = Frames::default();
    let sink = frames.sink();
    let run = AgentRun {
        browser: None,
        recovery: None,
        recovered_durable_task: None,
        recovered_turn: None,
        prepared_durable_task: None,
        run,
        memory,
        agent: &afr_guest_client::AgentSlot::unavailable(afr_guest_client::Unavailable::NoSandbox),
        mint: &CountingMint::never(),
        verbs: &afr_tools::CLOSED,
        checkpoint: &Discard,
        inbox: &crate::testing::NoInbox,
        events: &sink,
        meter: &Meter::default(),
        stop,
    };
    let output = engine.run(run).await.unwrap();
    (output, frames.taken())
}

/// Each completion frame's call id and status, in order.
pub(crate) fn completions(frames: &[ActivityFrame<'_>]) -> Vec<(String, ToolCallStatus)> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            ActivityFrame::ToolCallCompleted(done) => {
                Some((done.call_id.clone().into_owned(), done.status))
            }
            _other => None,
        })
        .collect()
}

/// Each start frame's call id, in order.
fn starts(frames: &[ActivityFrame<'_>]) -> Vec<String> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            ActivityFrame::ToolCallStarted(started) => Some(started.call_id.clone().into_owned()),
            _other => None,
        })
        .collect()
}

/// The argument a fetching call names its target by.
const URL_ARG: &str = "url";

#[tokio::test]
async fn should_report_known_zero_tool_calls() {
    let script = Script::new([vec![say("Please provide the run URL.")]]);
    let engine = engine(Vec::new(), &script);
    let run = payload(&[], unbounded());
    let (output, _frames) = drive(&engine, &run, &CancellationToken::new()).await;

    assert_eq!(output.result.content, "Please provide the run URL.");
    assert_eq!(
        serde_json::json!(output.trace),
        serde_json::json!({"calls": []})
    );
    assert_eq!(serde_json::json!(output.records), serde_json::json!([]));
}

#[tokio::test]
async fn test_loop_runs_tool_calls_until_answer() {
    let script = Script::new([
        vec![
            call(
                "p1",
                UPDATE_PLAN.name(),
                serde_json::json!({"operation": "add"}),
            ),
            call(
                "p2",
                UPDATE_PLAN.name(),
                serde_json::json!({"operation": "pow"}),
            ),
        ],
        vec![say("the sum is 4")],
    ]);
    let engine = engine(vec![Canned::boxed(&UPDATE_PLAN, "4")], &script);
    let run = payload(&[UPDATE_PLAN.name()], unbounded());

    let (output, _frames) = drive(&engine, &run, &CancellationToken::new()).await;

    assert_eq!(
        output.result.outcome,
        ResultOutcome::Completed(crate::Completed)
    );
    assert_eq!(output.result.content, "the sum is 4");
    let sent = script.sent();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0].tools,
        [UPDATE_PLAN.name()],
        "offered exactly the policy's tools"
    );
    assert!(
        sent[0]
            .instructions
            .starts_with("You are support-triage, a fleet in agentsfleet"),
        "the system prompt is the fixed text naming the fleet: {}",
        sent[0].instructions
    );
    assert_eq!(
        sent[0].messages,
        [Message::User("triage the failed run".to_owned())]
    );
    let fed_back: Vec<_> = sent[1].messages[2..].to_vec();
    assert_eq!(
        fed_back,
        [
            Message::ToolResult {
                call_id: "p1".to_owned(),
                output: "4".to_owned(),
                image: None,
            },
            Message::ToolResult {
                call_id: "p2".to_owned(),
                output: "4".to_owned(),
                image: None,
            },
        ]
    );
    assert_eq!(output.records.len(), 2);
    assert_eq!(output.trace.unwrap().calls.len(), 2);
}

#[tokio::test]
async fn test_loop_emits_one_start_one_end_per_call() {
    let script = Script::new([
        vec![
            call("a", UPDATE_PLAN.name(), serde_json::json!({})),
            call("b", UPDATE_PLAN.name(), serde_json::json!({})),
        ],
        vec![call("c", UPDATE_PLAN.name(), serde_json::json!({}))],
        vec![say("done")],
    ]);
    let engine = engine(vec![Canned::boxed(&UPDATE_PLAN, "4")], &script);

    let (output, frames) = drive(
        &engine,
        &payload(&[UPDATE_PLAN.name()], unbounded()),
        &CancellationToken::new(),
    )
    .await;

    assert_eq!(starts(&frames), ["1", "2", "3"]);
    let succeeded = ToolCallStatus::Succeeded;
    assert_eq!(
        completions(&frames),
        [
            ("1".to_owned(), succeeded),
            ("2".to_owned(), succeeded),
            ("3".to_owned(), succeeded)
        ]
    );
    let trace_ids: Vec<_> = output
        .trace
        .unwrap()
        .calls
        .iter()
        .map(|row| row.call_id.to_string())
        .collect();
    assert_eq!(trace_ids, ["1", "2", "3"]);
    let record_numbers: Vec<_> = output
        .records
        .iter()
        .map(|record| record.call_number)
        .collect();
    assert_eq!(record_numbers, [1, 2, 3]);
}

#[tokio::test(start_paused = true)]
async fn test_run_end_interrupts_open_calls_once() {
    let script = Script::new([vec![
        call("a", UPDATE_PLAN.name(), serde_json::json!({})),
        call(
            "b",
            "http_request",
            serde_json::json!({URL_ARG: "https://example.com"}),
        ),
    ]]);
    let engine = engine(
        vec![
            Canned::boxed(&UPDATE_PLAN, "4"),
            Canned::boxed(&HTTP_REQUEST, ""),
        ],
        &script,
    );
    let run = payload(&[UPDATE_PLAN.name(), "http_request"], unbounded());
    let stop = CancellationToken::new();
    let stopper = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        stop.cancel();
    };

    let ((output, frames), ()) = tokio::join!(drive(&engine, &run, &stop), stopper);

    assert_eq!(
        completions(&frames),
        [
            ("1".to_owned(), ToolCallStatus::Succeeded),
            ("2".to_owned(), ToolCallStatus::Interrupted)
        ]
    );
    let trace = output.trace.unwrap();
    let rows: Vec<_> = trace
        .calls
        .iter()
        .map(|row| (row.call_id.to_string(), row.status))
        .collect();
    assert_eq!(
        rows,
        [
            ("1".to_owned(), ToolCallStatus::Succeeded),
            ("2".to_owned(), ToolCallStatus::Interrupted)
        ]
    );
    assert_eq!(trace.calls[1].arguments[URL_ARG], "https://example.com");
    assert_eq!(
        output.records.len(),
        1,
        "an interrupted call has no output to record"
    );
    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a stopped run is not a completed one");
    };
    assert_eq!(failure.detail, DETAIL_STOPPED);
    assert_eq!(failure.class, None, "the supervisor's cut names the class");
}

#[tokio::test(start_paused = true)]
async fn a_dropped_run_still_closes_its_open_call_once() {
    let script = Script::new([vec![call("a", "http_request", serde_json::json!({}))]]);
    let engine = engine(vec![Canned::boxed(&HTTP_REQUEST, "")], &script);
    let run = payload(&["http_request"], unbounded());
    let frames = Frames::default();
    let sink = frames.sink();
    let stop = CancellationToken::new();
    let mint = CountingMint::never();
    let meter = Meter::default();
    let agent = afr_guest_client::AgentSlot::unavailable(afr_guest_client::Unavailable::NoSandbox);
    let run = engine.run(AgentRun {
        browser: None,
        recovery: None,
        recovered_durable_task: None,
        recovered_turn: None,
        prepared_durable_task: None,
        run: &run,
        memory: afr_memory::Seed::default(),
        agent: &agent,
        mint: &mint,
        verbs: &afr_tools::CLOSED,
        checkpoint: &Discard,
        inbox: &crate::testing::NoInbox,
        events: &sink,
        meter: &meter,
        stop: &stop,
    });

    let ended = tokio::time::timeout(Duration::from_secs(1), run).await;

    assert!(ended.is_err(), "the hanging call kept the run going");
    assert_eq!(
        completions(&frames.taken()),
        [("1".to_owned(), ToolCallStatus::Interrupted)]
    );
}
