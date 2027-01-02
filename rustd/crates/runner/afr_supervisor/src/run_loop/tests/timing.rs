//! The terminal line's segments: present and summing to the wall when the
//! run ran, absent where the run never reached them.
#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::time::Duration;

use af_core::test_util::trace::Capture;

use super::super::{EVENT_COMPLETED, EVENT_FAILED};
use crate::client::{Call, Verb};
use crate::test_support::{
    Answer, Behaviour, Builds, FLEET_ID, FakeAgent, FakeEngine, RUN_ID, Rig, daemon, payload,
};

const MEMORY_MS: &str = "memory_ms";
const SANDBOX_MS: &str = "sandbox_ms";
const MODEL_MS: &str = "model_ms";
const TOOLS_MS: &str = "tools_ms";
const REPORT_MS: &str = "report_ms";
const FIRST_TOKEN_MS: &str = "first_token_ms";
/// The three parts inside the sandbox segment, which the wall does not sum.
const PARTS: [&str; 3] = ["egress_ms", "prepare_ms", "checkout_ms"];
const CHECKOUT_MS: &str = "checkout_ms";
/// Six terminal fields, including five sequential time segments.
const FIELDS: [&str; 6] = [
    MEMORY_MS,
    SANDBOX_MS,
    MODEL_MS,
    TOOLS_MS,
    REPORT_MS,
    FIRST_TOKEN_MS,
];
const SUMMED: usize = 5;
const WALL_MS: &str = "wall_ms";
/// The failure's class, on a `run_failed` line only.
const CLASS: &str = "class";
/// How long the fake agent's run takes before it answers.
const MODEL_TAKES_MS: u64 = 50;
/// Distinct delays for the daemon's answers, so each segment is told apart.
const LOAD_TAKES: Duration = Duration::from_millis(40);
const REPORT_TAKES: Duration = Duration::from_millis(30);
/// How far the five segments may fall short of the wall.
const SLACK_MS: u64 = 5;

fn millis(line: &af_core::test_util::trace::CapturedEvent, field: &str) -> Option<u64> {
    line.field(field).map(|value| value.parse().unwrap())
}

fn ms(duration: Duration) -> Option<u64> {
    u64::try_from(duration.as_millis()).ok()
}

/// The daemon's ordinary answer to `call`, held back by `takes`.
fn late(call: &Call, takes: Duration) -> Answer {
    match daemon(|_call| None)(call) {
        Answer::Reply(bytes) => Answer::Late(takes, bytes),
        other => other,
    }
}

/// A native run that loaded, built a sandbox, ran and
/// reported logs every segment, and the six sum to the run's wall time.
#[tokio::test(start_paused = true)]
async fn test_run_completed_logs_its_segments() {
    let capture = Capture::install();
    let rig = Rig::new(
        daemon(|_call| None),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let acquired = capture.only("run_acquired");
    let assigned = payload(RUN_ID, FLEET_ID);
    assert_eq!(acquired.field("run_id"), Some(RUN_ID));
    assert_eq!(acquired.field("fleet_id"), Some(FLEET_ID));
    assert_eq!(
        acquired.field("turn_id"),
        Some(assigned.event.turn_id.as_ref())
    );
    let line = capture.only(EVENT_COMPLETED);
    let read: Vec<Option<u64>> = FIELDS.iter().map(|field| millis(&line, field)).collect();
    assert!(
        read.iter().all(Option::is_some),
        "every segment is on the line: {:?}",
        line.fields
    );
    let summed: u64 = read.iter().take(SUMMED).flatten().sum();
    let wall = millis(&line, WALL_MS).unwrap();
    assert!(
        wall.abs_diff(summed) <= SLACK_MS,
        "the five segments sum to the wall: {summed} vs {wall} ({:?})",
        line.fields
    );
    let model = millis(&line, MODEL_MS).unwrap();
    assert!(
        millis(&line, FIRST_TOKEN_MS).unwrap() <= model,
        "the first token is inside the model's time"
    );
    let parts: Vec<Option<u64>> = PARTS.iter().map(|part| millis(&line, part)).collect();
    assert!(
        parts.iter().take(2).all(Option::is_some),
        "a fresh sandbox logs its egress and prepare: {:?}",
        line.fields
    );
    assert_eq!(
        line.field(CHECKOUT_MS),
        None,
        "a run bound to no repository checks nothing out"
    );
}

/// Each segment times its own step: a late load is memory time, the agent's run is model time with no tool time,
/// and a late report is report time, so a stopwatch in the wrong place shows.
#[tokio::test(start_paused = true)]
async fn test_each_segment_times_its_own_step() {
    let capture = Capture::install();
    let rig = Rig::new(
        daemon(move |call| match call.verb {
            Verb::Load => Some(late(call, LOAD_TAKES)),
            Verb::Report => Some(late(call, REPORT_TAKES)),
            _ => None,
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let line = capture.only(EVENT_COMPLETED);
    assert_eq!(
        millis(&line, MEMORY_MS),
        ms(LOAD_TAKES),
        "the late load is memory time: {:?}",
        line.fields
    );
    assert_eq!(
        millis(&line, MODEL_MS),
        Some(MODEL_TAKES_MS),
        "setup is not model time"
    );
    assert_eq!(
        millis(&line, TOOLS_MS),
        Some(0),
        "a run that called no tool"
    );
    assert!(
        millis(&line, REPORT_MS).unwrap() >= ms(REPORT_TAKES).unwrap(),
        "the report post is report time: {:?}",
        line.fields
    );
    let summed: u64 = FIELDS
        .iter()
        .take(SUMMED)
        .filter_map(|field| millis(&line, field))
        .sum();
    let wall = millis(&line, WALL_MS).unwrap();
    assert!(wall.abs_diff(summed) <= SLACK_MS, "{summed} vs {wall}");
    assert_eq!(line.field(CLASS), None, "a completion carries no class");
}

/// A sandbox the engine refuses still leaves its segment and its parts on the
/// line, and the turn it no longer holds up runs on: the model's segment is
/// there, and no class, because the run completed.
#[tokio::test(start_paused = true)]
async fn test_a_refused_sandbox_still_logs_its_segment() {
    let capture = Capture::install();
    let rig = Rig::new(
        daemon(|_call| None),
        FakeEngine {
            build: Builds::Refused,
            ..FakeEngine::default()
        },
        FakeAgent::new(Behaviour::Answer),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let line = capture.only(EVENT_COMPLETED);
    for present in [
        MEMORY_MS, SANDBOX_MS, PARTS[0], PARTS[1], MODEL_MS, REPORT_MS,
    ] {
        assert!(
            line.field(present).is_some(),
            "{present}: {:?}",
            line.fields
        );
    }
    for absent in [CHECKOUT_MS, CLASS] {
        assert_eq!(line.field(absent), None, "{absent}: {:?}", line.fields);
    }
}

/// A run refused before its sandbox was sized logs what ran and leaves
/// what never started off the line, rather than at zero.
#[tokio::test(start_paused = true)]
async fn test_unstarted_segment_is_absent() {
    let capture = Capture::install();
    let rig = Rig::new(
        daemon(|call| {
            (call.verb == Verb::Load)
                .then(|| Answer::Fail(crate::error::refused(Verb::Load, 503, None)))
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let line = capture.only(EVENT_FAILED);
    assert!(
        millis(&line, MEMORY_MS).is_some(),
        "the load ran: {:?}",
        line.fields
    );
    assert!(millis(&line, REPORT_MS).is_some(), "the report settled");
    assert!(line.field(CLASS).is_some(), "a failure names its class");
    let unstarted = [SANDBOX_MS, MODEL_MS, TOOLS_MS, FIRST_TOKEN_MS];
    for absent in unstarted.into_iter().chain(PARTS) {
        assert_eq!(
            line.field(absent),
            None,
            "{absent} never started, so it is absent, not zero: {:?}",
            line.fields
        );
    }
}

/// A run carrying its window makes no memory read, so its terminal line has
/// no memory segment; one without a window reads memory and times the read.
#[tokio::test(start_paused = true)]
async fn test_no_memory_read_on_a_window_run() {
    let capture = Capture::install();
    let mut rig = Rig::new(
        daemon(|_call| None),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );
    let mut windowed = payload(RUN_ID, FLEET_ID);
    windowed.memory = Some(af_wire::memory::MemoryLoadResponse {
        memory: Vec::new(),
        shared: Vec::new(),
        publish: false,
    });

    rig.run(&windowed).await.unwrap();

    let read = rig.calls().iter().any(|call| call.verb == Verb::Load);
    let line = capture.only(EVENT_COMPLETED);
    assert_eq!((read, millis(&line, MEMORY_MS)), (false, None));
}

/// The run without a window reads memory once and logs how long it took.
#[tokio::test(start_paused = true)]
async fn test_memory_read_without_a_window() {
    let capture = Capture::install();
    let mut rig = Rig::new(
        move |call: &Call| {
            if call.verb == Verb::Load {
                late(call, LOAD_TAKES)
            } else {
                daemon(|_call| None)(call)
            }
        },
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let reads = rig
        .calls()
        .iter()
        .filter(|call| call.verb == Verb::Load)
        .count();
    let line = capture.only(EVENT_COMPLETED);
    assert_eq!((reads, millis(&line, MEMORY_MS)), (1, ms(LOAD_TAKES)));
}
