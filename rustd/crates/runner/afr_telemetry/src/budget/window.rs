//! The budget's one counter: a packed word for the current second.

use std::sync::atomic::{AtomicU64, Ordering};

/// The current second and how many spans it has admitted, as one word.
#[derive(Debug, Default)]
pub(super) struct SecondWindow(AtomicU64);

impl SecondWindow {
    /// Admits one span in second `now`, when the second has room under
    /// `limit`. A later second starts a fresh count; a second some other
    /// worker already moved past counts against the newer one, so the window
    /// never runs backwards.
    pub(super) fn take(&self, now: u32, limit: u32) -> bool {
        self.0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |packed| {
                let (second, used) = unpack(packed);
                let (second, used) = if now > second {
                    (now, 0)
                } else {
                    (second, used)
                };
                (used < limit).then(|| pack(second, used + 1))
            })
            .is_ok()
    }
}

/// `second` and `used` in one word: the second high, the count low.
fn pack(second: u32, used: u32) -> u64 {
    (u64::from(second) << 32) | u64::from(used)
}

/// The two halves [`pack`] joined.
fn unpack(packed: u64) -> (u32, u32) {
    let second = u32::try_from(packed >> 32).unwrap_or(u32::MAX);
    let used = u32::try_from(packed & u64::from(u32::MAX)).unwrap_or(u32::MAX);
    (second, used)
}
