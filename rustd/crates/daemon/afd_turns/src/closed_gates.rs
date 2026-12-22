//! Telling a fleet's open chats that approvals closed without an answer: a
//! person sent something else, or stopped the turn that asked.

use std::borrow::Cow;

use af_core::id::Uuid7;
use afd_api_wire::tail::TailFrame;

/// Publishes one `gate_resolved` frame per closed approval, best-effort: the
/// rows moved before this ran, and the next read finds them.
pub(crate) async fn announce(
    bus: &afd_bus::Handle,
    fleet: &Uuid7,
    gates: &[(Uuid7, Uuid7)],
    pending_approvals: i64,
    closed_by: &str,
) {
    let subject = afd_bus::Subject::ThreadItems(fleet.clone());
    for (gate, turn) in gates {
        let frame = TailFrame::GateResolved {
            gate_id: Cow::Borrowed(gate.as_str()),
            turn_id: Some(Cow::Borrowed(turn.as_str())),
            status: Cow::Borrowed(afd_api_wire::approval::status::ARCHIVED),
            resolved_by: Cow::Borrowed(closed_by),
            pending_approvals,
            counters: None,
        };
        let publication = bus.publish_frame(&subject, &frame).await;
        afd_bus::observe_notification(&subject, publication);
    }
}
