//! The human turn `task_start` binds a durable task against when the call
//! names no source turn.

use af_wire::run::{RunPayload, TaskSource};
use af_wire::turn::{TurnKind, message_of};

/// The human turn a fresh run, one with no checkpointed turn state, may bind
/// a durable task against.
///
/// The daemon computes `run.task_source` from the root human turn along
/// `resumes_turn_id`, with the human-turn eligibility and UTF-8 byte length
/// (Slack's `human_message` included) that `task_start` validates. Whenever
/// the daemon sends no `task_source`, a direct chat from a person falls back
/// to the current turn and its message's length.
pub(super) fn initial_task_source(run: &RunPayload<'_>) -> Option<TaskSource> {
    if let Some(source) = &run.task_source {
        return Some(source.clone());
    }
    let event = &run.event;
    (event.event_type == TurnKind::Chat
        && event.actor != "steer:api"
        && !event.actor.starts_with("fleet:"))
    .then(|| TaskSource {
        turn_id: event.turn_id.to_string(),
        bytes: message_of(&event.request_json).len(),
    })
}
