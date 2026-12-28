//! A settled report's completion stages, each recorded once on the existing
//! delivery-stage histogram.

use std::time::Duration;

use af_core::id::{ENTROPY_LEN, Uuid7};
use af_observability::test_util::Capture as Metrics;
use af_wire::report::RunSegments;
use jiff::Timestamp;

use super::completed;
use crate::run::affinity::Fence;
use crate::run::settle::Reported;

const DELIVERY_STAGE: &str = "agentsfleet_fleet_delivery_stage_seconds";

/// Held by both tests: the histogram is the process's, so one test's samples
/// would land inside the other's before-and-after window.
static STAGES_READ: std::sync::Mutex<()> = std::sync::Mutex::new(());
const STAGES: [&str; 5] = [
    "event_to_complete",
    "assign_to_report",
    "report_to_complete",
    "model",
    "tools",
];

/// When the fixture event was created.
const fn created() -> Timestamp {
    Timestamp::constant(1_767_225_600, 0)
}

/// The fixture instant `ms` after the event was created.
fn after(ms: u64) -> Timestamp {
    created()
        .checked_add(Duration::from_millis(ms))
        .unwrap_or_else(|_overflow| created())
}

/// A run issued 40 ms after its event.
fn payload() -> Result<Reported, &'static str> {
    let id = Uuid7::encode(created(), [7; ENTROPY_LEN])
        .map_err(|_unencodable| "a fixed timestamp and entropy encode to a Uuid7")?;
    Ok(Reported {
        addressed: false,
        lane_id: id.clone(),
        lane_type: af_core::lane::lane_type::CHAT.to_owned(),
        parent_lane_id: None,
        fleet_id: id.clone(),
        workspace_id: id.clone(),
        tenant_id: id.clone(),
        turn_id: id,
        actor: "api".to_owned(),
        posture: "platform".to_owned(),
        provider: "anthropic".to_owned(),
        model: "claude-opus-5".to_owned(),
        fence: Fence::from_i64(1),
        run_created_at: after(40),
        turn_created_at: created(),
        durable_task: false,
        catalogue_version: None,
    })
}

/// Each stage's sample count and seconds summed so far on `lane`.
fn read(metrics: &Metrics, lane: &str) -> Vec<(u64, f64)> {
    STAGES
        .iter()
        .map(|stage| {
            let labels = [("stage", *stage), ("lane", lane)];
            (
                metrics.histogram_count(DELIVERY_STAGE, &labels),
                metrics.histogram_sum(DELIVERY_STAGE, &labels),
            )
        })
        .collect()
}

/// The runner's own split of the run: model time, and tools time, which it
/// reports as zero when the run called none.
const fn split(tools_ms: u64) -> RunSegments {
    RunSegments {
        model_ms: Some(500),
        tools_ms: Some(tools_ms),
        memory_ms: None,
        checkpoint_ms: None,
        sandbox_wait_ms: None,
        settle_ms: None,
    }
}

/// A published completion records each stage once, the daemon's on its own
/// instants and the runner's as reported; a report that published nothing
/// records nothing.
#[test]
fn test_completion_records_every_stage_once() -> Result<(), &'static str> {
    let _stages = STAGES_READ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let metrics = Metrics::install();
    let run = payload()?;
    let before = read(&metrics, "chat");

    completed(&run, after(700), Some(after(900)), Some(split(80)));
    completed(&run, after(700), None, Some(split(80)));

    let expected = [900, 660, 200, 500, 80].map(|ms| Duration::from_millis(ms).as_secs_f64());
    // One sample each, and its seconds within a nanosecond of the span, so a
    // float's last bit cannot fail the test.
    let recorded: Vec<(u64, bool)> = read(&metrics, "chat")
        .into_iter()
        .zip(before)
        .zip(expected)
        .map(|(((count, sum), (count_before, sum_before)), seconds)| {
            (
                count - count_before,
                (sum - sum_before - seconds).abs() < 1e-9,
            )
        })
        .collect();
    assert_eq!(recorded, vec![(1, true); STAGES.len()]);
    Ok(())
}

// Value: protects=a chat's percentiles hold no durable task's minutes, and a
// run that called no tool adds no zero; fails_when=the lane is dropped or read
// from anywhere but the run's own thread, or an absent segment is recorded;
// why_new=one series held every lane; seam=the settled report's recorder.
#[test]
fn a_tasks_completion_stays_out_of_the_chat_lane() -> Result<(), &'static str> {
    let _stages = STAGES_READ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let metrics = Metrics::install();
    let mut run = payload()?;
    run.lane_type = af_core::lane::lane_type::TASK.to_owned();
    let counts = |lane| -> Vec<u64> {
        read(&metrics, lane)
            .into_iter()
            .map(|(count, _sum)| count)
            .collect()
    };
    let (chat, task) = (counts("chat"), counts("task"));

    completed(&run, after(700), Some(after(900)), Some(split(0)));

    assert_eq!(counts("chat"), chat, "no chat sample");
    let added: Vec<u64> = counts("task")
        .into_iter()
        .zip(task)
        .map(|(now, before)| now - before)
        .collect();
    assert_eq!(added, [1, 1, 1, 1, 0], "no tool was called");
    Ok(())
}
