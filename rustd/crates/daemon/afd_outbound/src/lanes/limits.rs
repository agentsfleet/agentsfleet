//! Concurrency, lane depth, and claim lease settings for outbound delivery.

use std::time::Duration;

use crate::delivery::{CLAIM_RENEW, CLAIM_TTL};

use super::{IN_FLIGHT_DELIVERIES, LANE_DEPTH};

/// Checked concurrency and claim lease settings for outbound delivery lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum vendor calls in flight across all lanes.
    pub max_in_flight_deliveries: usize,
    /// Maximum queued jobs per destination lane.
    pub lane_depth: usize,
    /// Duration a delivery claim holds without renewal.
    pub claim_ttl: Duration,
    /// Cadence at which a holder renews its claim while delivering.
    pub claim_renew: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_in_flight_deliveries: IN_FLIGHT_DELIVERIES,
            lane_depth: LANE_DEPTH,
            claim_ttl: CLAIM_TTL,
            claim_renew: CLAIM_RENEW,
        }
    }
}

impl Limits {
    /// Returns the claim renewal cadence capped at one third of `claim_ttl`.
    #[must_use]
    pub fn effective_renew(&self) -> Duration {
        let cap = Duration::from_secs(self.claim_ttl.as_secs() / 3).max(Duration::from_millis(1));
        self.claim_renew.min(cap)
    }
}
