//! The daemon's run clock: how long a run is granted, how often a runner rounds, and how long
//! silence is tolerated.
//!
//! Each is a key of the daemon's `[runner.*]` config section, whose file shape is
//! `agentsfleetd`'s. Their defaults and bounds are declared here, beside the [`RunSettings`]
//! that checks them at boot and the [`RunClock`] every store reads. The spans both ends of
//! the runner stream agree on are `af_core`'s `timing`, and the relationships between those
//! and these are asserted below.

use std::time::Duration;

use af_core::timing::{
    HEARTBEAT_SELF_FENCE_MARGIN, HOST_HEARTBEAT_INTERVAL, HOST_HEARTBEAT_TTL, MAX_RUN_SECONDS,
    RENEWAL_WINDOW, STREAM_ANSWER_TIMEOUT, STREAM_IDLE_TIMEOUT, STREAM_RECOVERY_BUDGET,
};

mod run;
pub use run::{MIN_HEARTBEAT_SECONDS, MIN_RUN_SECONDS, RunClock, RunSettings};

/// How long a host connection heartbeat stays valid before the daemon bulk-reaps its attempts,
/// and the span each `Up::Heartbeat` extends it by.
pub const RUN_TTL: Duration = HOST_HEARTBEAT_TTL;

/// Silence after which a runner is DERIVED offline by a fleet read.
///
/// Three host heartbeat lifetimes: an idle host beats every cycle, and a busy one
/// is reported `busy` by the live-run check before this threshold is consulted.
pub const RUNNER_OFFLINE_AFTER: Duration = RUN_TTL.saturating_mul(3);

/// How often a runner sends `Up::Heartbeat` to extend its host-connection heartbeat.
///
/// The default of the daemon's `heartbeat_interval_seconds`, advertised in `Down::Welcome`.
pub const HEARTBEAT_INTERVAL: Duration = HOST_HEARTBEAT_INTERVAL;

/// Continuous healthy native heartbeats required to lift automatic quarantine.
pub const UNCORDON_AFTER: Duration = HEARTBEAT_INTERVAL.saturating_mul(3);

/// The default of `[runner.sandboxes] max_idle_park_seconds`.
pub const SANDBOX_PARK_IDLE: Duration = Duration::from_mins(10);

// The relationships, proven at compile time, as `af_core`'s are.
const _: () = assert!(
    HEARTBEAT_INTERVAL.as_nanos()
        < RUN_TTL
            .saturating_sub(HEARTBEAT_SELF_FENCE_MARGIN)
            .as_nanos(),
    "a host heartbeat heartbeat cadence must stay strictly below the runner self-fence deadline"
);
const _: () = assert!(
    HEARTBEAT_INTERVAL.as_nanos() + STREAM_ANSWER_TIMEOUT.as_nanos() < RUN_TTL.as_nanos(),
    "a host heartbeat heartbeat must find a silent stream before the host heartbeat lapses"
);
const _: () = assert!(
    HEARTBEAT_INTERVAL.as_nanos() + STREAM_ANSWER_TIMEOUT.as_nanos()
        < STREAM_IDLE_TIMEOUT.as_nanos(),
    "an idle session's beat and its answer must land before the transport closes it"
);
const _: () = assert!(
    HEARTBEAT_INTERVAL.saturating_mul(2).as_nanos() < RUNNER_OFFLINE_AFTER.as_nanos(),
    "a session silent for two heartbeats must close before a fleet read derives its host offline"
);
const _: () = assert!(
    HEARTBEAT_INTERVAL.as_nanos()
        + STREAM_ANSWER_TIMEOUT.as_nanos()
        + STREAM_RECOVERY_BUDGET.as_nanos()
        + RENEWAL_WINDOW.as_nanos()
        < RUN_TTL.as_nanos(),
    "a failed heartbeat and bounded reconnect must leave a complete renewal window"
);
const _: () = assert!(
    RENEWAL_WINDOW.as_nanos() < RUN_TTL.as_nanos(),
    "a renewal must be attempted with slack left to retry before the deadline"
);
const _: () = assert!(
    HEARTBEAT_INTERVAL.as_nanos() < RUNNER_OFFLINE_AFTER.as_nanos(),
    "an idle host must heartbeat before a fleet read would derive it offline"
);
const _: () = assert!(
    HEARTBEAT_INTERVAL.as_nanos() < UNCORDON_AFTER.as_nanos()
        && UNCORDON_AFTER.as_nanos() < RUNNER_OFFLINE_AFTER.as_nanos(),
    "lifting quarantine requires several healthy beats before another offline interval"
);
const _: () = assert!(
    RUN_TTL.as_secs() <= MAX_RUN_SECONDS,
    "the default host heartbeat lifetime must be one a deployment may configure"
);

#[cfg(test)]
mod tests;
