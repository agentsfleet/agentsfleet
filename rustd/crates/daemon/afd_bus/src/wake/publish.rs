use af_core::{error_code::Coded as _, id::Uuid7};
use af_observability::{metrics::label::fleet::ReadyWake, producers};

use crate::{Handle, Subject};

/// Publish only after commit; failure cannot reject work already accepted. The bus
/// bounds the publish at its configured `publish_deadline_ms`.
///
/// Broadcasts `Subject::LaneReady` so every daemon replica with matching idle
/// runners wakes and claims disjoint rows via `FOR UPDATE SKIP LOCKED`.
pub async fn publish(bus: &Handle, owner: Uuid7) {
    let payload = owner.as_str();
    let Err(failure) = bus.publish(&Subject::LaneReady, payload).await else {
        return;
    };
    producers::fleet::ready_wake_failed(ReadyWake::Ring);
    let logged = failure.logged();
    let thread_id = payload;
    tracing::debug!(
        event = "turn_wake_ring_failed_thread",
        error_code = logged.error_code,
        reason = logged.reason,
        thread_id
    );
    {
        let (event, error_code, reason, message) = (
            &"turn_wake_ring_failed",
            &logged.error_code,
            &logged.reason,
            format_args!(
                "notification was lost; the bus owes its subject a gap, and the recovery pass that answers it finds the turn"
            ),
        );
        tracing::warn!(message, event, error_code, reason);
    };
}
