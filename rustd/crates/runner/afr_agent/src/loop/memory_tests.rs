#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::test_util::trace::Capture;
use af_egress::testing::{CountingMint, RecordingTransport};
use af_wire::memory::MemoryDelta;
use afr_tools::Catalog;
use afr_tools::catalog::{MEMORY_LIST, MEMORY_STORE};
use guffbolt::Chunk;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{EVENT_CHECKPOINT_FAILED, Loop};
use crate::engine::{AgentEngine, AgentRun, Checkpoint, Meter, RunOutput};
use crate::fixture::{Frames, Script, call, payload, say};
use crate::testing::{Discard, Recording};

const HANGING_CHECKPOINT_BOUND: Duration = Duration::from_secs(60);

/// The keys each checkpoint carried, in push order.
fn keys<'p>(pushes: &'p [Vec<MemoryDelta<'static>>]) -> Vec<Vec<&'p str>> {
    pushes
        .iter()
        .map(|push| push.iter().map(|delta| delta.key.as_ref()).collect())
        .collect()
}

#[tokio::test]
async fn the_memory_is_checkpointed_every_n_calls() {
    let stores = ["k1", "k2", "k3", "k4", "k5"].map(|key| {
        vec![call(
            key,
            MEMORY_STORE.name(),
            json!({"key": key, "content": "x"}),
        )]
    });
    let script = Script::new(stores.into_iter().chain([vec![say("stored")]]));
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(Catalog::hosted(Arc::new(transport)), script.replay());
    let every_two = json!({"memory_checkpoint_every": 2,
        "stage_chunk_threshold": 0.75, "model": "m", "context_cap_tokens": 0});
    let run = payload(&[MEMORY_STORE.name()], every_two);
    let (checkpoint, pushed) = Recording::new();
    let frames = Frames::default();
    let sink = frames.sink();

    engine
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
            mint: &CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &checkpoint,
            inbox: &crate::testing::NoInbox,
            events: &sink,
            meter: &Meter::default(),
            stop: &CancellationToken::new(),
        })
        .await
        .unwrap();

    frames.taken();
    let written: Vec<_> = pushed.try_iter().collect();
    assert_eq!(
        keys(&written),
        [vec!["k1", "k2"], vec!["k1", "k2", "k3", "k4"]],
        "every second call writes back all the run has stored; the fifth waits for the final push"
    );
}

/// Context knobs that checkpoint after every call.
fn every_call() -> serde_json::Value {
    json!({"memory_checkpoint_every": 1,
        "stage_chunk_threshold": 0.75, "model": "m", "context_cap_tokens": 0})
}

/// A checkpoint that never finishes, as a daemon that never answers would.
#[derive(Debug)]
struct Hanging;

#[async_trait::async_trait]
impl Checkpoint for Hanging {
    async fn push(&self, _memory: Vec<MemoryDelta<'static>>) -> crate::Result<()> {
        std::future::pending().await
    }
}

/// A checkpoint the daemon refuses every time.
#[derive(Debug)]
struct Refused;

#[async_trait::async_trait]
impl Checkpoint for Refused {
    async fn push(&self, _memory: Vec<MemoryDelta<'static>>) -> crate::Result<()> {
        Err(crate::Error::checkpoint(af_providers::Error::refused(503)))
    }
}

/// The key of the one note the checkpoint tests store.
const HELD: &str = "held";

/// A model call storing the note under [`HELD`].
fn store_held() -> Chunk {
    call(
        "store",
        MEMORY_STORE.name(),
        json!({"key": HELD, "content": "x"}),
    )
}

/// Runs a run that stores one entry and then answers, checkpointing after
/// every call into `checkpoint`.
async fn store_then_answer(checkpoint: &dyn Checkpoint) -> RunOutput {
    let script = Script::new([vec![store_held()], vec![say("answered")]]);
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(Catalog::hosted(Arc::new(transport)), script.replay());
    let run = payload(&[MEMORY_STORE.name()], every_call());
    let frames = Frames::default();
    let sink = frames.sink();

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
            mint: &CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint,
            inbox: &crate::testing::NoInbox,
            events: &sink,
            meter: &Meter::default(),
            stop: &CancellationToken::new(),
        })
        .await
        .unwrap();
    frames.taken();
    output
}

#[tokio::test]
async fn a_refused_checkpoint_is_logged_under_its_code_and_the_run_goes_on() {
    let capture = Capture::install();

    let output = store_then_answer(&Refused).await;

    assert_eq!(output.result.content, "answered");
    let failed = capture.only(EVENT_CHECKPOINT_FAILED);
    assert_eq!(failed.level, tracing::Level::WARN);
    let code = af_providers::Error::refused(503).code();
    assert_eq!(failed.field("error_code"), Some(code.as_str()));
    assert_eq!(failed.field("run_id"), Some("run-1"));
}

#[tokio::test]
async fn a_discarded_checkpoint_fails_nothing_and_leaves_the_final_push_whole() {
    let capture = Capture::install();

    let output = store_then_answer(&Discard).await;

    assert_eq!(output.result.content, "answered");
    assert!(
        capture
            .events()
            .iter()
            .all(|event| event.field("event") != Some(EVENT_CHECKPOINT_FAILED)),
        "a discarded checkpoint is not a failed one"
    );
    let pushed: Vec<_> = output
        .memory
        .iter()
        .map(|delta| delta.key.as_ref())
        .collect();
    assert_eq!(pushed, [HELD], "the final push still carries it");
}

#[tokio::test(start_paused = true)]
async fn a_checkpoint_that_never_answers_does_not_outlive_the_run() {
    let script = Script::new([vec![store_held()], vec![say("never reached")]]);
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(Catalog::hosted(Arc::new(transport)), script.replay());
    let run = payload(&[MEMORY_STORE.name()], every_call());
    let frames = Frames::default();
    let sink = frames.sink();
    let stop = CancellationToken::new();
    let stopper = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        stopper.cancel();
    });

    let ran = tokio::time::timeout(
        HANGING_CHECKPOINT_BOUND,
        engine.run(AgentRun {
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
            mint: &CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &Hanging,
            inbox: &crate::testing::NoInbox,
            events: &sink,
            meter: &Meter::default(),
            stop: &stop,
        }),
    )
    .await;
    frames.taken();

    ran.unwrap().unwrap();
}

#[tokio::test]
async fn a_cadence_with_nothing_stored_pushes_nothing() {
    let list = || vec![call("l", MEMORY_LIST.name(), json!({}))];
    let script = Script::new([list(), list(), vec![say("nothing stored")]]);
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(Catalog::hosted(Arc::new(transport)), script.replay());
    let run = payload(&[MEMORY_LIST.name()], every_call());
    let (checkpoint, pushed) = Recording::new();
    let frames = Frames::default();
    let sink = frames.sink();

    engine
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
            mint: &CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &checkpoint,
            inbox: &crate::testing::NoInbox,
            events: &sink,
            meter: &Meter::default(),
            stop: &CancellationToken::new(),
        })
        .await
        .unwrap();
    frames.taken();

    assert_eq!(pushed.try_iter().count(), 0);
}
