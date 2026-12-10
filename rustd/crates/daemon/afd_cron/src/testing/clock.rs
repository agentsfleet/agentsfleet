//! Controllable monotonic clock for deterministic timer and liveness tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};

/// Thread-safe, cloneable fake clock driven explicitly by tests.
#[derive(Debug, Clone)]
pub struct FakeClock {
    now: Arc<Mutex<Timestamp>>,
}

impl FakeClock {
    /// Starts the clock at `initial`.
    #[must_use]
    pub fn new(initial: Timestamp) -> Self {
        Self {
            now: Arc::new(Mutex::new(initial)),
        }
    }

    /// Reads the current fake instant.
    #[must_use]
    pub fn now(&self) -> Timestamp {
        *self
            .now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Moves the clock directly to `instant`.
    pub fn set(&self, instant: Timestamp) {
        let mut guard = self
            .now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = instant;
    }

    /// Advances the clock forward by `delta` and returns the new instant.
    #[must_use]
    pub fn advance(&self, delta: Duration) -> Timestamp {
        let mut guard = self
            .now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let signed = SignedDuration::try_from(delta).unwrap_or(SignedDuration::MAX);
        *guard = guard.checked_add(signed).unwrap_or(Timestamp::MAX);
        *guard
    }
}
