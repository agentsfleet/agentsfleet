//! Repeated runtime compaction uses the real loop and its provider/storage boundaries.
#![expect(
    clippy::unwrap_used,
    reason = "test fixture failures are test failures"
)]
use super::Loop;
use crate::{
    AgentEngine as _, AgentRun, Meter,
    fixture::{Canned, Frames, call, payload, say, spent, unbounded},
    testing::Discard,
};
use af_providers::{Connect, Provider};
use af_wire::{
    activity::ActivityFrame,
    context::{ContextProgress, ContextState},
    policy::ExecutionPolicy,
    run::RunPayload,
};
use afr_tools::catalog::UPDATE_PLAN;
use futures_util::{StreamExt as _, stream::BoxStream};
use guffbolt::{Chunk, End, Inputs, Message, Request};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio_util::sync::CancellationToken;

const TURNS: usize = 55;
const TOKENS_PER_MESSAGE: u64 = 1_000;
const GOAL_CONSTRAINT: &str = "preserve the goal";

fn summary() -> String {
    serde_json::json!({"goal":"finish all fifty-five steps","constraints":[GOAL_CONSTRAINT],
        "decisions":[],"completed":[],"remaining":["continue working"],"references":[]})
    .to_string()
}

#[derive(Debug, Default)]
struct Seen {
    normal: AtomicUsize,
    summaries: AtomicUsize,
    messages: Mutex<Vec<Vec<Message>>>,
}
#[derive(Debug, Clone)]
struct Model {
    seen: Arc<Seen>,
    failure: SummaryFailure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SummaryFailure {
    None,
    Invalid,
    Truncated,
    /// The summary call's own connection drops mid-stream.
    SummaryLost,
    /// The provider refuses the summary call with a status.
    SummaryRefused,
    /// The fourth ordinary call's connection drops mid-stream, before any summary.
    OrdinaryLost,
}

/// The sentence a genuine `af_providers` lost connection reports.
const LOST_DETAIL: &str = "the connection to the model provider was lost mid-turn";

/// Whether `request` is a compaction's summary call.
fn is_summary(request: &Request<'_>) -> bool {
    request.instructions == af_context::SUMMARY_INSTRUCTIONS
}

fn dropped() -> af_providers::Error {
    af_providers::Error::lost(std::io::Error::new(
        std::io::ErrorKind::ConnectionReset,
        "synthetic reset",
    ))
}
impl Connect for Model {
    fn admit(&self, _: &ExecutionPolicy<'_>) -> af_providers::Result<()> {
        Ok(())
    }
    fn connect(&self, _: &RunPayload<'_>) -> af_providers::Result<Box<Provider>> {
        Ok(Box::new(self.clone()))
    }
}
impl guffbolt::Model for Model {
    type Error = af_providers::Error;

    fn measure(&self, request: Request<'_>) -> af_providers::Result<u64> {
        // The external scripted wire's framing: deterministic pressure after
        // complete tool pairs, independent of machine speed or reported usage.
        Ok(if is_summary(&request) {
            100
        } else {
            100 + request.messages.len() as u64 * TOKENS_PER_MESSAGE
        })
    }
    fn stream<'a>(&'a self, request: Request<'a>) -> BoxStream<'a, af_providers::Result<Chunk>> {
        let mut chunks = if is_summary(&request) {
            self.seen.summaries.fetch_add(1, Ordering::SeqCst);
            assert_eq!(request.tools, &[]);
            assert!(!request.single_attempt, "a summary reopens like any call");
            assert_eq!(
                request.max_output_tokens,
                Some(2_048),
                "the model's whole allowance, which the window still holds"
            );
            if self.failure == SummaryFailure::SummaryRefused {
                return futures_util::stream::iter([Err(af_providers::Error::refused(400))])
                    .boxed();
            }
            if self.failure == SummaryFailure::SummaryLost {
                let partial: Vec<af_providers::Result<Chunk>> =
                    vec![Ok(say("{\"goal\":")), Err(dropped())];
                return futures_util::stream::iter(partial).boxed();
            }
            let summary = summary();
            vec![
                say(if self.failure == SummaryFailure::Invalid {
                    "unusable notes"
                } else {
                    &summary
                }),
                spent(100, 0, 5),
            ]
        } else {
            assert_ne!(request.tools, []);
            assert!(request.messages.iter().any(|message| matches!(
                message,
                Message::User { parts }
                    if parts.iter().any(|part| part.as_text().is_some_and(|text| text.contains("triage the failed run")))
            )));
            self.seen
                .messages
                .lock()
                .unwrap()
                .push(request.messages.to_vec());
            let index = self.seen.normal.fetch_add(1, Ordering::SeqCst);
            if self.failure == SummaryFailure::OrdinaryLost && index == 3 {
                let partial: Vec<af_providers::Result<Chunk>> =
                    vec![Ok(say("partial ")), Err(dropped())];
                return futures_util::stream::iter(partial).boxed();
            }
            if index == TURNS {
                vec![say("all steps finished"), spent(100, 0, 1)]
            } else {
                vec![
                    call(
                        &format!("step-{index}"),
                        UPDATE_PLAN.name(),
                        serde_json::json!({}),
                    ),
                    spent(100, 0, 1),
                ]
            }
        };
        chunks.push(Chunk::End(End {
            cut: is_summary(&request) && self.failure == SummaryFailure::Truncated,
            ..End::default()
        }));
        futures_util::stream::iter(chunks.into_iter().map(Ok)).boxed()
    }
    fn inputs(&self) -> Inputs {
        Inputs::TEXT
    }
}

async fn run(failure: SummaryFailure) -> (crate::RunOutput, Arc<Seen>, Meter) {
    run_of(compaction_run(), failure).await
}

async fn run_of(
    run: RunPayload<'static>,
    failure: SummaryFailure,
) -> (crate::RunOutput, Arc<Seen>, Meter) {
    let seen = Arc::new(Seen::default());
    let engine = Loop::new(
        afr_tools::Catalog::new(vec![Canned::boxed(&UPDATE_PLAN, "completed step")]),
        Model {
            seen: Arc::clone(&seen),
            failure,
        },
    );
    let meter = Meter::default();
    let frames = Frames::default();
    let output = engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: None,
            recovered_durable_task: None,
            recovered_turn: None,
            prepared_durable_task: None,
            run: &run,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &Discard,
            inbox: &crate::testing::NoInbox,
            events: &frames.sink(),
            meter: &meter,
            stop: &CancellationToken::new(),
        })
        .await
        .unwrap();
    let frames = frames.taken();
    assert!(
        !format!("{frames:?}").contains(GOAL_CONSTRAINT),
        "private summary is never a visible answer frame"
    );
    assert_progress(
        &frames,
        seen.summaries.load(Ordering::SeqCst),
        failure != SummaryFailure::None,
    );
    (output, seen, meter)
}

fn assert_progress(frames: &[ActivityFrame<'_>], summaries: usize, reject: bool) {
    let notices: Vec<_> = frames
        .iter()
        .filter_map(|frame| match frame {
            ActivityFrame::ContextProgress(progress) => Some(*progress),
            _ => None,
        })
        .collect();
    let expected: Vec<_> = (1..=summaries)
        .flat_map(|generation| {
            [
                ContextProgress {
                    generation: generation as u64,
                    state: ContextState::Summarizing,
                },
                ContextProgress {
                    generation: generation as u64,
                    state: if reject {
                        ContextState::Interrupted
                    } else {
                        ContextState::Resuming
                    },
                },
            ]
        })
        .collect();
    assert_eq!(
        notices, expected,
        "each root summary announces one guarded outcome"
    );
}

/// A provider that takes a shorter prompt than its window: the run summarizes
/// for that prompt, as it would for a window of that size.
#[tokio::test]
async fn a_shorter_longest_prompt_starts_the_summaries_the_window_would_not() {
    let mut run = compaction_run();
    run.policy.model_context_tokens = 1_000_000;
    run.policy.context.context_cap_tokens = 1_000_000;
    let inference = run.policy.inference.as_mut().unwrap();
    inference.max_input_tokens = Some(10_000);

    let (output, seen, _meter) = run_of(run, SummaryFailure::None).await;

    assert_eq!(output.result.content, "all steps finished");
    assert!(seen.summaries.load(Ordering::SeqCst) > 1);
}

#[tokio::test]
async fn repeated_compaction_continues_past_turn_forty_two_and_keeps_tools_and_goal() {
    let (output, seen, meter) = run(SummaryFailure::None).await;
    assert_eq!(output.result.content, "all steps finished");
    assert_eq!(output.records.len(), TURNS);
    assert_eq!(seen.normal.load(Ordering::SeqCst), TURNS + 1);
    let summaries = seen.summaries.load(Ordering::SeqCst);
    assert!(summaries > 1, "the test must cross repeated compactions");
    assert_eq!(meter.backlog(), TURNS + 1 + summaries);
    assert_eq!(meter.read().output, (TURNS + 1 + summaries * 5) as u64);
    assert!(
        seen.messages
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .iter()
            .any(|message| matches!(
                message,
                Message::User { parts }
                    if parts.iter().any(|part| part.as_text().is_some_and(|text| text.contains("finish all fifty-five steps")))
            ))
    );
}

#[tokio::test]
async fn unusable_summary_retains_known_charge_without_running_more_tools() {
    for failure in [SummaryFailure::Invalid, SummaryFailure::Truncated] {
        let (output, seen, meter) = run(failure).await;
        assert_ne!(output.result.content, "all steps finished");
        assert_eq!(seen.summaries.load(Ordering::SeqCst), 1);
        assert_eq!(meter.backlog(), seen.normal.load(Ordering::SeqCst) + 1);
        assert_eq!(
            meter.read().output,
            seen.normal.load(Ordering::SeqCst) as u64 + 5
        );
        assert!(output.records.len() < TURNS);
    }
}

/// The run's failure; none when it did not fail.
fn failed(output: crate::RunOutput) -> Option<crate::Failure<'static>> {
    let crate::ResultOutcome::Failed(failure) = output.result.outcome else {
        return None;
    };
    Some(crate::Failure {
        class: failure.class,
        detail: failure.detail.into_owned().into(),
    })
}

/// A summary the model cut at its output cap, or answered with unusable
/// notes, never touched the transport, so the run reports no lost connection
/// and no `transport_loss`; the record names the refusing guard instead.
#[tokio::test]
async fn an_unusable_summary_is_not_reported_as_a_lost_connection() {
    for failure in [SummaryFailure::Truncated, SummaryFailure::Invalid] {
        let (output, seen, _) = run(failure).await;
        assert_eq!(seen.summaries.load(Ordering::SeqCst), 1, "{failure:?}");
        let report = failed(output).unwrap();
        assert_eq!(
            report.detail,
            "the conversation could not be compacted to fit the model's context window: summary",
            "{failure:?}: the turn's record names the guard that refused"
        );
        assert_ne!(
            report.class,
            Some(af_wire::report::FailureClass::TransportLoss),
            "{failure:?}"
        );
    }
}

/// A summary whose own stream drops is a genuine transport loss,
/// with no tools run after it and no second summary attempt.
#[tokio::test]
async fn a_summary_whose_connection_drops_stays_a_transport_loss() {
    let (output, seen, _) = run(SummaryFailure::SummaryLost).await;
    assert_eq!(
        seen.summaries.load(Ordering::SeqCst),
        1,
        "output was shown, so the call is not opened again"
    );
    let records = output.records.len();
    let report = failed(output).unwrap();
    assert_eq!(
        report.class,
        Some(af_wire::report::FailureClass::TransportLoss)
    );
    assert_eq!(report.detail, LOST_DETAIL);
    assert!(records < TURNS);
}

/// A provider's refusal of the summary call is reported as that refusal, as
/// on any call: no class, the status in its detail, and no lost connection.
#[tokio::test]
async fn a_refused_summary_is_reported_as_the_refusal() {
    let (output, seen, _) = run(SummaryFailure::SummaryRefused).await;
    assert_eq!(seen.summaries.load(Ordering::SeqCst), 1);
    let report = failed(output).unwrap();
    assert_eq!(report.class, None);
    assert_eq!(
        report.detail,
        "the model provider refused the turn with status 400"
    );
}

/// An ordinary call that loses its stream is a transport loss, and
/// no compaction ran.
#[tokio::test]
async fn an_ordinary_call_whose_connection_drops_is_a_transport_loss() {
    let (output, seen, _) = run(SummaryFailure::OrdinaryLost).await;
    assert_eq!(seen.summaries.load(Ordering::SeqCst), 0);
    let records = output.records.len();
    let report = failed(output).unwrap();
    assert_eq!(
        report.class,
        Some(af_wire::report::FailureClass::TransportLoss)
    );
    assert_eq!(report.detail, LOST_DETAIL);
    assert_eq!(
        records, 3,
        "each completed call recorded once, none replayed"
    );
}

/// Each way a fit can fail reports as what it is: a provider's own failure
/// as itself, a boundary that is not the provider's by its guard, and a
/// refusing guard by name, none of them a lost connection.
#[test]
fn a_fit_failure_reports_the_provider_failure_or_the_refusing_guard() {
    let refused = super::conversation::reported(af_context::Error::boundary(
        af_providers::Error::refused(400),
    ));
    assert_eq!(
        refused.detail(),
        "the model provider refused the turn with status 400"
    );
    assert_eq!(refused.failure_class(), None);

    let other = super::conversation::reported(af_context::Error::boundary(std::io::Error::other(
        "not a provider failure",
    )));
    assert_eq!(
        other.detail(),
        "the conversation could not be compacted to fit the model's context window: boundary"
    );
    assert_eq!(other.failure_class(), None);

    let guard = super::conversation::reported(af_context::Error::stale());
    assert_eq!(
        guard.detail(),
        "the conversation could not be compacted to fit the model's context window: stale"
    );
    assert_eq!(guard.failure_class(), None);
}

fn compaction_run() -> RunPayload<'static> {
    let mut run = payload(&[UPDATE_PLAN.name()], unbounded());
    run.run_id = "01900000-0000-7000-8000-000000000001".into();
    run.policy.model_context_tokens = 10_000;
    run.policy.context.context_cap_tokens = 10_000;
    run.policy.context.stage_chunk_threshold = 0.90;
    run.policy.inference = Some(af_wire::inference::ModelInference {
        api: af_wire::inference::InferenceApi::Chat,
        base_url: "https://models.example.com/v1".into(),
        dialect: None,
        max_output_tokens: 2_048,
        max_input_tokens: None,
        inputs: af_wire::inference::default_inputs(),
    });
    run
}
