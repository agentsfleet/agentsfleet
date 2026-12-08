//! Bounded label sets for credit-tranche replenishments and async billing settlement.

use crate::metrics::label::closed_set;

closed_set! {
    /// Account balance tier for a credit-tranche or per-attempt hold operation.
    TrancheTier {
        /// Account balance at or above the high-balance threshold.
        High => "high",
        /// Account balance between the mid and high thresholds.
        Mid => "mid",
        /// Account balance below the tranche threshold using per-attempt holds.
        Hold => "hold",
    }
}

closed_set! {
    /// Result of a credit-tranche or hold lifecycle operation.
    TrancheOutcome {
        /// A new tranche or hold was leased against `billing.wallets.reserved_nanos`.
        Leased => "leased",
        /// An active tranche or hold was returned to `billing.wallets.reserved_nanos`.
        Released => "released",
        /// Available balance could not satisfy the tranche or hold request.
        Exhausted => "exhausted",
    }
}

closed_set! {
    /// Coarse batch-size bucket for asynchronous billing settlement commits.
    SettlerBatchBucket {
        /// One to ten usage events settled in one batch.
        Small => "1_10",
        /// Eleven to one hundred usage events settled in one batch.
        Medium => "11_100",
        /// One hundred one to five hundred usage events settled in one batch.
        Large => "101_500",
        /// More than five hundred usage events settled in one batch.
        Full => "501_plus",
    }
}

impl SettlerBatchBucket {
    /// Maps a positive settled event count to its bounded bucket label.
    #[must_use]
    pub const fn of(count: u64) -> Self {
        match count {
            0..=10 => Self::Small,
            11..=100 => Self::Medium,
            101..=500 => Self::Large,
            501.. => Self::Full,
        }
    }
}
