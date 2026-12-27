//! How many times an answer is offered to a vendor, and how long between.
//!
//! # The inline schedule is `backon`'s, backed by durable Postgres backoff
//!
//! Each claimed delivery pass runs a short inline jittered schedule (`backon`,
//! 3 attempts, 200 ms–800 ms) so brief blips clear without a database round trip
//! and without stalling the destination's lane. If all inline attempts end
//! retryably (or the vendor sends a `Retry-After` longer than the inline
//! ceiling), the lane reschedules `loops.done_app_turns.claim_expires_at` on
//! an escalating durable schedule (`5 s → 30 s → 2 min → 10 min → 30 min`,
//! capped at [`DURABLE_MAX_PASSES`] passes) before abandoning the answer.

use std::time::Duration;

use backon::ExponentialBuilder;
use garde::Validate;
use serde::Deserialize;

/// Inline delivery attempts per durable pass before rescheduling or abandoning.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub struct RetrySettings {
    /// Total sends per durable pass, including the first send.
    #[garde(range(min = 1))]
    pub max_attempts: usize,
    /// Initial jittered exponential pause.
    #[garde(range(min = 1, max = self.max_backoff_ms))]
    pub initial_backoff_ms: u64,
    /// Exponential ceiling before jitter; cancellation and claim loss still win.
    #[garde(range(min = 1))]
    pub max_backoff_ms: u64,
}

impl Default for RetrySettings {
    fn default() -> Self {
        Self {
            max_attempts: DELIVERY_ATTEMPTS,
            // limit: CN03
            initial_backoff_ms: 200,
            // limit: CN03
            max_backoff_ms: 800,
        }
    }
}

/// Checked inline and durable delivery retry policy.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    attempts: usize,
    first: Duration,
    maximum: Duration,
    durable_passes: i64,
    durable_delay_override: Option<Duration>,
}

impl RetryPolicy {
    /// Default inline and durable delivery retry policy.
    pub const DEFAULT: Self = Self {
        attempts: DELIVERY_ATTEMPTS,
        first: FIRST_DELAY,
        maximum: MAX_DELAY,
        durable_passes: DURABLE_MAX_PASSES,
        durable_delay_override: None,
    };

    /// Accepts only finite positive startup settings.
    #[must_use]
    pub fn new(settings: &garde::Valid<RetrySettings>) -> Self {
        Self {
            attempts: settings.max_attempts,
            first: Duration::from_millis(settings.initial_backoff_ms),
            maximum: Duration::from_millis(settings.max_backoff_ms),
            durable_passes: DURABLE_MAX_PASSES,
            durable_delay_override: None,
        }
    }

    /// Overrides the durable pass ceiling (at least 1).
    #[must_use]
    pub const fn with_durable_passes(mut self, passes: i64) -> Self {
        self.durable_passes = if passes < 1 { 1 } else { passes };
        self
    }

    /// Overrides the durable wait between passes (primarily for tests).
    #[must_use]
    pub const fn with_durable_delay(mut self, delay: Duration) -> Self {
        self.durable_delay_override = Some(delay);
        self
    }

    /// The standard library schedule with total attempts translated to retries.
    #[must_use]
    pub const fn schedule(self) -> ExponentialBuilder {
        ExponentialBuilder::new()
            .with_min_delay(self.first)
            .with_max_delay(self.maximum)
            .with_max_times(self.attempts - 1)
            .with_jitter()
    }

    /// Maximum inline delay before handing a vendor `Retry-After` wait to durable scheduling.
    #[must_use]
    pub const fn max_inline_delay(self) -> Duration {
        self.maximum
    }

    /// Maximum durable passes before permanent abandonment.
    #[must_use]
    pub const fn durable_max_passes(self) -> i64 {
        self.durable_passes
    }

    /// Durable wait before the next pass after `attempt_count` failed passes,
    /// honoring any vendor `Retry-After` hint up to [`DURABLE_BACKOFF_MAX`].
    #[must_use]
    pub fn durable_backoff(self, attempt_count: i64, retry_after: Option<Duration>) -> Duration {
        self.durable_delay_override.map_or_else(
            || durable_backoff(attempt_count, retry_after),
            |fixed| {
                retry_after
                    .map_or(fixed, |hint| fixed.max(hint))
                    .min(DURABLE_BACKOFF_MAX)
            },
        )
    }
}

/// Inline attempts per durable delivery pass.
// limit: CN03
pub const DELIVERY_ATTEMPTS: usize = 3;

/// The first inline delay, and the base the rest double from.
// limit: CN03
const FIRST_DELAY: Duration = Duration::from_millis(200);

/// The ceiling one inline delay may reach.
// limit: CN03
const MAX_DELAY: Duration = Duration::from_millis(800);

/// Maximum durable passes on `loops.done_app_turns` before an answer is abandoned.
// limit: CN03
pub const DURABLE_MAX_PASSES: i64 = 6;

/// Escalating durable waits between passes (5 s, 30 s, 2 min, 10 min, 30 min).
// limit: CN03
pub const DURABLE_BACKOFF_SECS: [u64; 5] = [5, 30, 120, 600, 1_800];

/// Longest durable wait honored for a vendor `Retry-After` header.
// limit: CN03
pub const DURABLE_BACKOFF_MAX: Duration = Duration::from_mins(30);

/// Computes the durable wait before the next delivery pass after
/// `attempt_count` failed passes, honoring any vendor `Retry-After` hint up to
/// [`DURABLE_BACKOFF_MAX`].
#[must_use]
pub fn durable_backoff(attempt_count: i64, retry_after: Option<Duration>) -> Duration {
    let index = usize::try_from(attempt_count.saturating_sub(1))
        .unwrap_or(0)
        .min(DURABLE_BACKOFF_SECS.len().saturating_sub(1));
    let scheduled = DURABLE_BACKOFF_SECS
        .get(index)
        .copied()
        .map_or(DURABLE_BACKOFF_MAX, Duration::from_secs);
    retry_after
        .map_or(scheduled, |hint| scheduled.max(hint))
        .min(DURABLE_BACKOFF_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durable_backoff_escalates_and_honors_bounded_retry_after() {
        assert_eq!(durable_backoff(1, None), Duration::from_secs(5));
        assert_eq!(durable_backoff(2, None), Duration::from_secs(30));
        assert_eq!(durable_backoff(3, None), Duration::from_mins(2));
        assert_eq!(durable_backoff(4, None), Duration::from_mins(10));
        assert_eq!(durable_backoff(5, None), Duration::from_mins(30));
        assert_eq!(durable_backoff(99, None), Duration::from_mins(30));
        assert_eq!(durable_backoff(0, None), Duration::from_secs(5));

        assert_eq!(
            durable_backoff(1, Some(Duration::from_secs(45))),
            Duration::from_secs(45)
        );
        assert_eq!(
            durable_backoff(2, Some(Duration::from_secs(10))),
            Duration::from_secs(30)
        );
        assert_eq!(
            durable_backoff(1, Some(Duration::from_hours(4))),
            DURABLE_BACKOFF_MAX
        );
    }
}
