//! The activity verb: live-tail frames a runner forwards while its child works.
//!
//! A runner holds no bus connection, so it ships progress frames here and the
//! daemon publishes them on the fleet's tail subject for the dashboard.
//!
//! # Best-effort, and what that actually licenses
//!
//! A dropped frame is cosmetic — the durable record is the report — so a
//! publish that fails is logged and the verb still answers. What is NOT
//! best-effort is authorization: the target names a run this runner's stream
//! session was assigned, because without that a runner could publish onto a
//! fleet it holds no run on and write into somebody else's live tail.
//!
//! Ordinary cosmetic frames remain available after supersession. Durable task
//! progress additionally checks and locks current thread and run ownership in
//! its write statement before assigning daemon observation sequences. The fence
//! also scopes call ids a run publishes (`activity/published.rs`).
//!
//! # The vocabulary bridge
//!
//! This is the one seam where the runner's frame names become the dashboard's.
//! They are NOT the same vocabulary: `fleet_response_chunk` on the wire is
//! `chunk` on the channel, and that single rename is the whole reason a
//! translation type exists rather than the wire frame being re-serialized.
//! `Published::of` is total over [`ActivityFrame`], so a new frame variant
//! fails the build until somebody decides what the dashboard calls it.

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use af_observability::metrics::label::fleet::{DeliveryLane, DeliveryStage};
use af_observability::producers;
use af_wire::activity::ActivityFrame;
use jiff::Timestamp;

use self::published::Published;
use crate::error::{Result, query};
use crate::run::envelope::Acquired;
use crate::run::sql;
use crate::run::store::Runs;

mod history;
mod published;
#[cfg(feature = "test-util")]
mod vocabulary;

#[cfg(feature = "test-util")]
pub use self::vocabulary::{ACTIVITY_VARIANTS, RenderedFrame, rendered_frames};

/// A frame could not be published; the tail loses it and the run does not care.
const EVENT_DROPPED: &str = "activity_frame_dropped";

/// What one publish needs: whose channel, and which event the frames belong to.
#[derive(Debug, Clone)]
pub struct Target {
    /// The fleet whose channel carries the tail.
    pub fleet_id: Uuid7,
    /// The event the frames describe.
    pub turn_id: Uuid7,
    /// Both instants are stamped by the control plane, so their differences
    /// from activity receipt do not compare clocks across hosts.
    pub run_created_at: Timestamp,
    /// Producer event timestamp in epoch milliseconds.
    pub turn_created_at: Timestamp,
    /// The lane the turn runs on.
    pub lane: DeliveryLane,
    /// Expired or superseded holders can publish cosmetic frames but cannot
    /// contribute a latency sample to the active-run histogram.
    pub timing_eligible: bool,
    /// The run's fencing token, distinct per assignment of the fleet. Kept as the
    /// column's own `i64`: it only scopes a cosmetic id, so a value this daemon
    /// never writes is no reason to refuse the tail.
    pub fence: i64,
}

impl Target {
    /// The target of the run just issued at `run_created_at` for `acquired`.
    pub(crate) fn issued(acquired: &Acquired, run_created_at: Timestamp) -> Self {
        Self {
            fleet_id: acquired.fleet_id.clone(),
            turn_id: acquired.turn_id.clone(),
            run_created_at,
            turn_created_at: acquired.turn_created_at,
            lane: DeliveryLane::of(&acquired.lane_type),
            timing_eligible: true,
            fence: acquired.fence.as_i64(),
        }
    }
}

impl Runs {
    /// Retain task observations only while the supplied run still owns its thread.
    /// Returns no history when ownership changed or a competing transaction holds it.
    ///
    /// # Errors
    /// Reports database failures while saving bounded progress.
    pub async fn retain_durable_task_activity(
        &self,
        target: &Target,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        records: &[af_wire::activity::DurableTaskActivityRecord],
    ) -> Result<Option<af_wire::activity::DurableTaskActivityHistory>> {
        let mut connection = self.pool().acquire().await?;
        let history: Option<sqlx::types::Json<af_wire::activity::DurableTaskActivityHistory>> =
            sqlx::query_scalar(include_str!("durable_task_history.sql"))
                .bind(&target.fleet_id)
                .bind(&target.turn_id)
                .bind(sqlx::types::Json(records))
                .bind(run_id)
                .bind(runner_id)
                .bind(target.fence)
                .bind(sql::RUN_STATUS_ACTIVE)
                .fetch_optional(&mut *connection)
                .await
                .map_err(query("retain task progress before live publication"))?;
        Ok(history.map(|value| value.0))
    }

    /// Publish one batch of frames to `target`'s channel.
    ///
    /// Never fails the verb. Each frame is encoded independently so one
    /// unencodable frame does not silence the rest of the batch. The encodable
    /// frames are published together in order; a bus outage costs the tail
    /// rather than the run.
    pub async fn publish_activity(&self, target: &Target, frames: &[ActivityFrame<'_>]) {
        let fleet = target.fleet_id.as_str();
        let streams = self.streams();
        let mut payloads = Vec::with_capacity(frames.len());
        for frame in frames {
            // `args_redacted` arrives as a STRING holding JSON. Parsing it into
            // a tree only to splice it back out would build and drop a whole
            // value per tool call. `RawValue` says "these bytes are already
            // JSON": it validates the syntax and keeps the bytes, so the frame
            // is checked without ever being materialised.
            let owned;
            let published = match Published::of(target, frame) {
                Ok(value) => {
                    owned = value;
                    &owned
                }
                Err(malformed) => {
                    {
                        let (fleet_id, reason, event, message) = (
                            &fleet,
                            &malformed,
                            &EVENT_DROPPED,
                            format_args!(
                                "a frame carried arguments that are not JSON; the tail loses it"
                            ),
                        );
                        tracing::debug!(message, fleet_id, %reason, event);
                    };
                    continue;
                }
            };
            // Strings, integers, flags and JSON `Published::of` already
            // validated: serializing that to a `String` cannot fail, so there is
            // no drop arm to take.
            payloads.extend(serde_json::to_string(published).ok());
        }
        if let Err(unreachable_queue) = streams
            .publish_batch(
                &afd_bus::Subject::ThreadItems(target.fleet_id.clone()),
                &payloads,
            )
            .await
        {
            let Logged { error_code, reason } = unreachable_queue.logged();
            {
                let (fleet_id, event, message) = (
                    &fleet,
                    &EVENT_DROPPED,
                    format_args!(
                        "the queue would not take a live-tail batch; the run is unaffected"
                    ),
                );
                tracing::debug!(message, error_code, fleet_id, reason, event);
            };
        }
    }
}

impl crate::run::pull::RunService {
    /// Publish from a session's confirmed target without another run-target lookup.
    /// Task progress still saves canonical history under its live database fence.
    ///
    /// # Errors
    /// Preserves failures to retain durable task observations.
    pub async fn activity_for_target(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        target: &Target,
        frames: &[ActivityFrame<'_>],
    ) -> Result<()> {
        let retained: Vec<_> = frames
            .iter()
            .filter_map(ActivityFrame::durable_task_activity)
            .collect();
        let published: std::borrow::Cow<'_, [ActivityFrame<'_>]> = if retained.is_empty() {
            std::borrow::Cow::Borrowed(frames)
        } else if target.timing_eligible {
            let history = self
                .runs
                .retain_durable_task_activity(target, runner_id, run_id, &retained)
                .await?;
            std::borrow::Cow::Owned(history::canonical(frames, &history.unwrap_or_default()))
        } else {
            // A superseded worker cannot attach unsequenced task progress to a live event.
            std::borrow::Cow::Owned(
                frames
                    .iter()
                    .filter(|frame| frame.durable_task_activity().is_none())
                    .cloned()
                    .collect(),
            )
        };
        record_first_chunk(target, frames);
        self.runs.publish_activity(target, &published).await;
        Ok(())
    }
}

/// The first chunk carries the runner's agent-relative duration once; all later
/// chunks carry none. The two daemon-side samples come from one clock read and
/// are skipped if the clock moved back.
fn record_first_chunk(target: &Target, frames: &[ActivityFrame<'_>]) {
    if !target.timing_eligible {
        return;
    }
    let Some(first_ms) = first_visible_candidate_ms(frames) else {
        return;
    };
    let received_at = af_core::clock::now();
    for (stage, since) in [
        (DeliveryStage::AssignToFirstChunk, target.run_created_at),
        (DeliveryStage::EventToFirstChunk, target.turn_created_at),
    ] {
        producers::fleet::delivery_stage(
            stage,
            target.lane,
            af_core::clock::elapsed(since, received_at),
        );
    }
    producers::fleet::delivery_stage(
        DeliveryStage::RunToFirstChunk,
        target.lane,
        core::time::Duration::from_millis(first_ms),
    );
}

fn first_visible_candidate_ms(frames: &[ActivityFrame<'_>]) -> Option<u64> {
    frames.iter().find_map(|frame| match frame {
        ActivityFrame::FleetResponseChunk(body)
            if body.stream_start && body.stream_contiguous && body.stream_seq == 0 =>
        {
            body.first_chunk_after_ms
        }
        ActivityFrame::DurableTaskDecisionStarted(_)
        | ActivityFrame::DurableTaskDecisionCompleted(_)
        | ActivityFrame::DurableTaskTransferProgress(_)
        | ActivityFrame::ContextProgress(_)
        | ActivityFrame::ToolCallStarted(_)
        | ActivityFrame::FleetResponseChunk(_)
        | ActivityFrame::ToolCallCompleted(_)
        | ActivityFrame::ToolCallProgress(_)
        | ActivityFrame::ProcessStarted(_)
        | ActivityFrame::ProcessExited(_) => None,
    })
}

#[cfg(test)]
mod tests;
