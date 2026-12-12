//! Deterministic `test-util` harness for timers, recurring crons, and liveness
//! sweeps — zero external scheduler containers and zero wall-clock sleeps.

mod clock;
mod liveness;
mod scheduler;

pub use self::clock::FakeClock;
pub use self::liveness::{
    FakeLivenessMonitor, HEAD_REFRESH_INITIAL_BACKOFF, HEAD_REFRESH_MAX_BACKOFF,
    HEAD_REFRESH_MAX_RETRIES, LivenessEvent, RetryDecision, RunLivenessRecord,
};
pub use self::scheduler::{FakeScheduler, FiredEntry, ScheduledEntry};
