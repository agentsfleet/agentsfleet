//! What this conversation's input really costs, learned from its provider.
//!
//! The estimate counts one token to every four bytes. That runs low on JSON and
//! on most scripts but Latin, and it counts nothing for an image. So the input
//! the provider reported for the last call stands for that call's own estimate:
//! what the next request adds to it counts as estimated, and a request smaller
//! than it is measured in the same proportion.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// One loop's measure of its own input. A child's text is not its parent's, so
/// each loop learns its own.
#[derive(Debug)]
pub(crate) struct Load {
    /// The estimate of the request last planned.
    planned: u64,
    /// The last call's estimate, and what the provider said it was: never less.
    learned: (u64, u64),
    /// The input the provider reported for the call that just ended; zero for
    /// none, or once it was learned from.
    reported: AtomicU64,
    /// Whether the call underway showed any text.
    showed: AtomicBool,
}

impl Load {
    pub(super) const fn new() -> Self {
        Self {
            planned: 0,
            learned: (0, 0),
            reported: AtomicU64::new(0),
            showed: AtomicBool::new(false),
        }
    }

    /// `estimate` corrected by the last call, never below itself.
    pub(crate) fn measured(&self, estimate: u64) -> u64 {
        let (planned, actual) = self.learned;
        if estimate >= planned {
            return actual.saturating_add(estimate - planned);
        }
        let scaled = u128::from(estimate) * u128::from(actual);
        u64::try_from(scaled.div_ceil(u128::from(planned))).unwrap_or(u64::MAX)
    }

    /// A request estimated at `estimate` is the next one sent.
    pub(super) const fn plan(&mut self, estimate: u64) {
        self.planned = estimate;
    }

    /// Learns from the call that ended since the last one, if any did.
    pub(super) fn learn(&mut self) {
        let reported = std::mem::take(self.reported.get_mut());
        if reported > 0 {
            self.learned = (self.planned, reported.max(self.planned));
        }
    }

    /// Learns that the request last planned was longer than the `window`
    /// tokens its model reads, so the same one never measures as fitting again.
    pub(super) fn refused(&mut self, window: u32) {
        let actual = self.measured(self.planned).max(u64::from(window));
        self.learned = (self.planned, actual);
    }

    /// A model call starts.
    pub(crate) fn started(&self) {
        self.showed.store(false, Ordering::Relaxed);
    }

    /// The call underway showed text.
    pub(crate) fn show(&self) {
        self.showed.store(true, Ordering::Relaxed);
    }

    /// Whether the call that just ended showed text.
    pub(super) fn has_shown(&self) -> bool {
        self.showed.load(Ordering::Relaxed)
    }

    /// The provider reported `tokens` of input for the call that just ended.
    pub(crate) fn report(&self, tokens: u64) {
        self.reported.store(tokens, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[path = "load_tests.rs"]
mod tests;
