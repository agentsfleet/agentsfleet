//! Best-effort live-tail publication for cross-turn subagent lifecycle events
//! (`subagent_spawned`, `subagent_messaged`, `subagent_settled`).

use std::borrow::Cow;

use af_core::id::Uuid7;
use afd_api_wire::tail::TailFrame;

use crate::run::store::Runs;

/// Subagent settlement details carried post-commit so `publish_rollup_outcome`
/// emits `subagent_settled` without re-querying the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettleTail {
    /// Fleet channel owning the conversation tree.
    pub fleet_id: Uuid7,
    /// Turn that observed settlement (child turn or wakeup message ID).
    pub turn_id: Uuid7,
    /// Direct parent lane identifier.
    pub parent_lane_id: Uuid7,
    /// Settled child lane identifier.
    pub child_lane_id: Uuid7,
    /// Per-invocation role label.
    pub role: String,
    /// Workspace isolation mode.
    pub workspace_mode: String,
    /// Terminal or waiting status (`completed`, `waiting`, `failed`, `cancelled`).
    pub status: String,
}

/// Parameters for publishing a `subagent_spawned` or `subagent_messaged` frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SubagentEvent<'a> {
    pub(crate) fleet_id: &'a Uuid7,
    pub(crate) turn_id: &'a Uuid7,
    pub(crate) parent_lane_id: &'a Uuid7,
    pub(crate) child_lane_id: &'a Uuid7,
    pub(crate) role: &'a str,
    pub(crate) workspace_mode: &'a str,
    pub(crate) status: &'a str,
}

async fn publish_frame(runs: &Runs, fleet_id: &Uuid7, frame: &TailFrame<'_>) {
    let Ok(payload) = serde_json::to_string(frame) else {
        return;
    };
    let subject = afd_bus::Subject::ThreadItems(fleet_id.clone());
    if let Err(err) = runs.streams().publish(&subject, &payload).await {
        let (event, fleet_id, reason) = (
            &"subagent_tail_frame_dropped",
            fleet_id.as_str(),
            err.to_string(),
        );
        tracing::debug!(event, fleet_id, reason);
    }
}

/// Publishes `subagent_spawned` after a child subagent lane commits.
pub(crate) async fn publish_spawned(runs: &Runs, event: SubagentEvent<'_>) {
    let frame = TailFrame::SubagentSpawned {
        turn_id: Cow::Borrowed(event.turn_id.as_str()),
        parent_lane_id: Cow::Borrowed(event.parent_lane_id.as_str()),
        child_lane_id: Cow::Borrowed(event.child_lane_id.as_str()),
        role: Cow::Borrowed(event.role),
        workspace_mode: Cow::Borrowed(event.workspace_mode),
        status: Cow::Borrowed(event.status),
        counters: None,
    };
    publish_frame(runs, event.fleet_id, &frame).await;
}

/// Publishes `subagent_messaged` after a cross-lane message commits.
pub(crate) async fn publish_messaged(runs: &Runs, event: SubagentEvent<'_>, direction: &str) {
    let frame = TailFrame::SubagentMessaged {
        turn_id: Cow::Borrowed(event.turn_id.as_str()),
        parent_lane_id: Cow::Borrowed(event.parent_lane_id.as_str()),
        child_lane_id: Cow::Borrowed(event.child_lane_id.as_str()),
        role: Cow::Borrowed(event.role),
        workspace_mode: Cow::Borrowed(event.workspace_mode),
        direction: Cow::Borrowed(direction),
        status: Cow::Borrowed(event.status),
        counters: None,
    };
    publish_frame(runs, event.fleet_id, &frame).await;
}

/// Publishes `subagent_settled` after a subagent completes, waits, fails, or is cancelled.
pub(crate) async fn publish_settled(runs: &Runs, tail: &SettleTail) {
    let frame = TailFrame::SubagentSettled {
        turn_id: Cow::Borrowed(tail.turn_id.as_str()),
        parent_lane_id: Cow::Borrowed(tail.parent_lane_id.as_str()),
        child_lane_id: Cow::Borrowed(tail.child_lane_id.as_str()),
        role: Cow::Borrowed(&tail.role),
        workspace_mode: Cow::Borrowed(&tail.workspace_mode),
        status: Cow::Borrowed(&tail.status),
        counters: None,
    };
    publish_frame(runs, &tail.fleet_id, &frame).await;
}
