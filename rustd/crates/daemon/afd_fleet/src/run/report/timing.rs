//! A settled report's stages: three on this daemon's clock, and the model's and
//! the tools' share of the run on the runner's.
//!
//! ```text
//!   event created ──────────────── event_to_complete ─────────────────► published
//!   run assigned ── assign_to_report ──► report received ── report_to_complete ──┘
//! ```
//!
//! Every instant is the daemon's own: the event's and the run's creation are
//! the run row's columns, the receipt is the verb's `now`, and the publish is
//! read when the frame went out. No runner clock is compared, so skew between
//! hosts cannot bend a sample; the model's and the tools' time are durations
//! the runner measured whole. A report that closed no event row published
//! nothing, and records nothing. A run that called no tool has no tools sample:
//! its runner reports zero, which would pull every percentile toward it.

use core::time::Duration;

use af_observability::metrics::label::fleet::{DeliveryLane, DeliveryStage};
use af_observability::producers;
use af_wire::report::RunSegments;
use jiff::Timestamp;

use crate::run::settle::Reported;

/// Records the stages of a report whose completion was published at
/// `completed_at`, received at `received`, its run's time split by `segments`.
pub(super) fn completed(
    run: &Reported,
    received: Timestamp,
    completed_at: Option<Timestamp>,
    segments: Option<RunSegments>,
) {
    let Some(completed) = completed_at else {
        return;
    };
    let lane = DeliveryLane::of(&run.lane_type);
    for (stage, from, to) in stages(run, received, completed) {
        producers::fleet::delivery_stage(stage, lane, af_core::clock::elapsed(from, to));
    }
    let segments = segments.unwrap_or_default();
    for (stage, ms) in [
        (DeliveryStage::Model, segments.model_ms),
        (
            DeliveryStage::Tools,
            segments.tools_ms.filter(|spent| *spent > 0),
        ),
    ] {
        if let Some(ms) = ms {
            producers::fleet::delivery_stage(stage, lane, Duration::from_millis(ms));
        }
    }
}

/// Each stage with the two instants it spans.
const fn stages(
    run: &Reported,
    received: Timestamp,
    completed: Timestamp,
) -> [(DeliveryStage, Timestamp, Timestamp); 3] {
    [
        (
            DeliveryStage::EventToComplete,
            run.turn_created_at,
            completed,
        ),
        (DeliveryStage::AssignToReport, run.run_created_at, received),
        (DeliveryStage::ReportToComplete, received, completed),
    ]
}

#[cfg(all(test, feature = "test-util"))]
#[path = "timing_tests.rs"]
mod tests;
