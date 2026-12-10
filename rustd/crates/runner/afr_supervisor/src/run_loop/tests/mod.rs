//! Native run behavior grouped by completion, renewal, and startup failure.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::sync::atomic::Ordering;
use std::time::Duration;

use af_core::id::Uuid7;
use bytes::Bytes;
use tokio::time::Instant;

use super::ACTIVITY_DRAIN_WAIT;
use crate::client::{Call, Verb};
use crate::egress::Egress;
use crate::error;
use crate::test_support::ROUND;
use crate::test_support::{
    Answer, Behaviour, FAILURE_REASON, FENCING, FLEET_ID, FakeAgent, FakeEngine, OUTCOME,
    PROCESSED, RENEWAL_TERMINATE, RUN_ID, RUNNER_CRASH, Rig, STARTUP_POSTURE, daemon, payload,
    position, reported,
};
use crate::turns::FleetTurns;

/// The metered fields a renewal and a report carry, by their wire names.
const TOKENS: &str = "tokens";
const INPUT_TOKENS: &str = "input_tokens";
const CACHED_INPUT_TOKENS: &str = "cached_input_tokens";
const OUTPUT_TOKENS: &str = "output_tokens";
const REQUESTS: &str = "requests";

/// One answer the test daemon gives before its defaults.
type Special = fn(&Call) -> Option<Answer>;

fn rig(special: Special, engine: FakeEngine, behaviour: Behaviour) -> Rig {
    Rig::new(daemon(special), engine, FakeAgent::new(behaviour))
}

fn healthy(_call: &Call) -> Option<Answer> {
    None
}

fn renewal_lost(call: &Call) -> Option<Answer> {
    matches!(call.verb, Verb::Heartbeat | Verb::Renew)
        .then(|| Answer::Fail(error::refused(call.verb, 409, None)))
}

mod build;
mod build_endings;
mod completion;
mod failures;
mod lost;
mod renewal;
mod usage;

pub(in crate::run_loop) mod recovery;
