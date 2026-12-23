//! Building a rig model for a route.

/// A rig model with rig's own idle timer off: a turn's one idle deadline is
/// its [`Timeouts`](crate::wire::Timeouts), which an embedder may set longer.
#[expect(
    clippy::disallowed_methods,
    reason = "the one place a rig model is built, so its timer is off everywhere"
)]
pub(super) fn untimed<W, T>(wire: W, transport: T) -> rig_core::Model<W, T> {
    rig_core::Model::new(wire, transport).with_idle_timeout(None)
}
