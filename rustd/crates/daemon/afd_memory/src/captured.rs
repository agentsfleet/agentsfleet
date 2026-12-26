//! What one capture of a run's notes did, and how it is counted.

use af_observability::producers::memory;

/// What one capture wrote, and what it declined to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Captured {
    /// Entries upserted.
    pub stored: usize,
    /// Entries refused for shape, and shares from a fleet that may not publish.
    pub skipped: usize,
    /// Of `skipped`, the shares refused for want of the publish grant.
    pub unpublished: usize,
    /// Rows the retention sweep removed.
    pub swept: u64,
}

impl Captured {
    /// Records what this capture stored and what it would not.
    pub fn record(&self) {
        let count = |size: usize| u64::try_from(size).unwrap_or(u64::MAX);
        memory::captured(count(self.stored));
        memory::capture_skipped(count(self.skipped));
    }
}
