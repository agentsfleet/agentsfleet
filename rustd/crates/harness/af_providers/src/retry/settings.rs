//! Independent limits for physical sends and eligible stream reopenings.

use garde::Validate;
use guffbolt_ai::wire::Retry;
use serde::Deserialize;
use std::time::Duration;

/// Total attempts include the first send or opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub struct RetrySettings {
    /// HTTP sends within one opening, before any response body is consumed.
    #[garde(range(min = 1))]
    pub max_attempts: usize,
    /// Reopenings are allowed only before visible output or known spend.
    #[garde(range(min = 1))]
    pub max_stream_open_attempts: usize,
    /// Initial exponential delay, with jitter.
    #[garde(range(min = 1), custom(within_retry_after_ceiling(&self.max_retry_after_seconds)))]
    pub initial_backoff_ms: u64,
    /// A larger Retry-After ends the attempt instead of sleeping.
    #[garde(range(min = 1))]
    pub max_retry_after_seconds: u64,
}

fn within_retry_after_ceiling(
    ceiling_seconds: &u64,
) -> impl FnOnce(&u64, &()) -> garde::Result + '_ {
    move |initial_backoff_ms, ()| {
        let ceiling_ms = ceiling_seconds.saturating_mul(1_000);
        if *initial_backoff_ms > ceiling_ms {
            return Err(garde::Error::new(
                "initial_backoff_ms must not exceed max_retry_after_seconds",
            ));
        }
        Ok(())
    }
}

impl Default for RetrySettings {
    fn default() -> Self {
        Self {
            // limit: CH02
            max_attempts: 5,
            // limit: CH03
            max_stream_open_attempts: 6,
            // limit: CH04
            initial_backoff_ms: 1000,
            // limit: CH05
            max_retry_after_seconds: 60,
        }
    }
}

/// Checked settings shared by all run providers on one runner: the wire's
/// retry, built from settings startup proved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy(Retry);

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl RetryPolicy {
    /// The wire's own five sends and six eligible openings.
    pub const DEFAULT: Self = Self(Retry::DEFAULT);

    /// Constructs the policy after startup validation.
    #[must_use]
    pub fn new(settings: &garde::Valid<RetrySettings>) -> Self {
        Self(
            Retry::DEFAULT
                .with_attempts(settings.max_attempts)
                .with_openings(settings.max_stream_open_attempts)
                .with_backoff(Duration::from_millis(settings.initial_backoff_ms))
                .with_wait_ceiling(Duration::from_secs(settings.max_retry_after_seconds)),
        )
    }

    /// The retry the wire sends and opens each turn under.
    #[must_use]
    pub const fn wire(self) -> Retry {
        self.0
    }
}
