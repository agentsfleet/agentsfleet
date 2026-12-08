//! Deterministic in-memory liveness monitor for testing `MIN(run_expires_at)`,
//! reconnect supersede, replica drain, silence wakeups, and head-refresh backoff.

use std::collections::BTreeMap;
use std::time::Duration;

use af_core::id::Uuid7;
use jiff::{SignedDuration, Timestamp};

use super::FakeClock;

/// Initial head-refresh retry delay (`2s`, 2x backoff, `60s` cap, max 5 tries).
pub const HEAD_REFRESH_INITIAL_BACKOFF: Duration = Duration::from_secs(2);
/// Maximum head-refresh retry delay.
pub const HEAD_REFRESH_MAX_BACKOFF: Duration = Duration::from_secs(60);
/// Maximum head-refresh attempts before marking a durable task `blocked`.
pub const HEAD_REFRESH_MAX_RETRIES: u32 = 5;

/// Tracked active run lease inside [`FakeLivenessMonitor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseRecord {
    /// Run holding the lease.
    pub run_id: Uuid7,
    /// Runner currently executing the run.
    pub runner_id: Uuid7,
    /// Fleet owning the thread.
    pub fleet_id: Uuid7,
    /// Expiry timestamp of the lease.
    pub expires_at: Timestamp,
    /// Whether the lease has already been reaped.
    pub reaped: bool,
}

/// Event emitted by [`FakeLivenessMonitor`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LivenessEvent {
    /// A lapsed run lease was reaped.
    LeaseReaped {
        /// Reaped run identifier.
        run_id: Uuid7,
        /// Fleet owning the reaped run.
        fleet_id: Uuid7,
        /// Timestamp when the lease was reaped.
        at: Timestamp,
    },
    /// A parked or offline fleet was woken immediately.
    ThreadWoken {
        /// Fleet whose thread was woken.
        fleet_id: Uuid7,
        /// Timestamp when the wake was emitted.
        at: Timestamp,
    },
}

/// Outcome of scheduling a `head_refresh_retry` after `HeadRefresh::Unavailable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    /// Retry scheduled at `fire_at` after `delay`.
    RetryAt {
        /// 1-based retry attempt number.
        attempt: u32,
        /// Computed exponential backoff delay.
        delay: Duration,
        /// Scheduled fire timestamp.
        fire_at: Timestamp,
    },
    /// Exhausted [`HEAD_REFRESH_MAX_RETRIES`] attempts; caller marks task `blocked`.
    Blocked,
}

/// Deterministic liveness monitor driven by [`FakeClock`].
#[derive(Debug, Clone)]
pub struct FakeLivenessMonitor {
    clock: FakeClock,
    leases: BTreeMap<Uuid7, LeaseRecord>,
    reaper_armed: bool,
    events: Vec<LivenessEvent>,
}

impl FakeLivenessMonitor {
    /// Builds a monitor bound to `clock`.
    #[must_use]
    pub const fn new(clock: FakeClock) -> Self {
        Self {
            clock,
            leases: BTreeMap::new(),
            reaper_armed: false,
            events: Vec::new(),
        }
    }

    /// Registers an active run lease and ensures the reaper stays armed.
    pub fn register_lease(
        &mut self,
        run_id: Uuid7,
        runner_id: Uuid7,
        fleet_id: Uuid7,
        expires_at: Timestamp,
    ) {
        self.leases.insert(
            run_id.clone(),
            LeaseRecord {
                run_id,
                runner_id,
                fleet_id,
                expires_at,
                reaped: false,
            },
        );
        self.reaper_armed = true;
    }

    /// Returns `MIN(run_expires_at)` across all active (unreaped) leases.
    #[must_use]
    pub fn earliest_expiry(&self) -> Option<Timestamp> {
        self.leases
            .values()
            .filter(|lease| !lease.reaped)
            .map(|lease| lease.expires_at)
            .min()
    }

    /// Whether the lease reaper remains active across supersede and drain transitions.
    #[must_use]
    pub const fn reaper_armed(&self) -> bool {
        self.reaper_armed
    }

    /// Simulates a runner reconnect supersede: keeps reaper armed when live runs exist.
    pub fn supersede_runner(&mut self, runner_id: &Uuid7) {
        if self
            .leases
            .values()
            .any(|lease| !lease.reaped && lease.runner_id == *runner_id)
        {
            self.reaper_armed = true;
        }
    }

    /// Simulates a draining replica handing off live runs: keeps reaper armed.
    pub fn drain_replica(&mut self) {
        if self.leases.values().any(|lease| !lease.reaped) {
            self.reaper_armed = true;
        }
    }

    /// Simulates `record_silence` returning parked/offline fleets and emitting immediate wakes.
    pub fn record_silence(&mut self, parked_fleets: &[Uuid7]) {
        let now = self.clock.now();
        for fleet_id in parked_fleets {
            self.events.push(LivenessEvent::ThreadWoken {
                fleet_id: fleet_id.clone(),
                at: now,
            });
        }
    }

    /// Reaps every active lease with `expires_at <= clock.now()`.
    pub fn reap_due(&mut self) -> Vec<Uuid7> {
        if !self.reaper_armed {
            return Vec::new();
        }
        let now = self.clock.now();
        let mut reaped = Vec::new();
        for lease in self.leases.values_mut() {
            if !lease.reaped && lease.expires_at <= now {
                lease.reaped = true;
                reaped.push(lease.run_id.clone());
                self.events.push(LivenessEvent::LeaseReaped {
                    run_id: lease.run_id.clone(),
                    fleet_id: lease.fleet_id.clone(),
                    at: now,
                });
            }
        }
        self.reaper_armed = self.leases.values().any(|lease| !lease.reaped);
        reaped
    }

    /// Computes bounded exponential backoff (`2s`, 2x, `60s` max, 5 retries -> `Blocked`).
    #[must_use]
    pub fn head_refresh_backoff(&self, prior_attempts: u32) -> RetryDecision {
        if prior_attempts >= HEAD_REFRESH_MAX_RETRIES {
            return RetryDecision::Blocked;
        }
        let factor = 1_u32.checked_shl(prior_attempts).unwrap_or(u32::MAX);
        let delay = HEAD_REFRESH_INITIAL_BACKOFF
            .saturating_mul(factor)
            .min(HEAD_REFRESH_MAX_BACKOFF);
        let signed = SignedDuration::try_from(delay).unwrap_or(SignedDuration::MAX);
        let fire_at = self
            .clock
            .now()
            .checked_add(signed)
            .unwrap_or(Timestamp::MAX);
        RetryDecision::RetryAt {
            attempt: prior_attempts.saturating_add(1),
            delay,
            fire_at,
        }
    }

    /// All liveness events recorded in chronological order.
    #[must_use]
    pub fn events(&self) -> &[LivenessEvent] {
        &self.events
    }
}
