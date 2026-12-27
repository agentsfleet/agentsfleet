//! The runner's calls to model providers.

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

/// Longest one decision call may take, matching the daemon's decision call
/// budget (`DT03`) so startup refuses values the protocol would clamp.
const DECISION_CALL_TIMEOUT_SECONDS_MAX: u64 = af_wire::durable_task::DECISION_TIME.as_secs();

/// Calls to model providers.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct ProviderTuning {
    /// How long connecting to a provider for a decision call may take.
    #[garde(range(min = 1, max = self.decision_call_timeout_seconds))]
    pub decision_connect_timeout_seconds: u64,
    /// How long one decision call may take, its whole reply included.
    #[garde(range(min = 1, max = DECISION_CALL_TIMEOUT_SECONDS_MAX))]
    pub decision_call_timeout_seconds: u64,
}

impl Default for ProviderTuning {
    fn default() -> Self {
        let decision = af_providers::decision::DecisionTimeouts::DEFAULT;
        Self {
            decision_connect_timeout_seconds: decision.connect.as_secs(),
            decision_call_timeout_seconds: decision.physical.as_secs(),
        }
    }
}

impl ProviderTuning {
    /// How long a decision call may take to connect, and to finish.
    pub(in crate::config) const fn decision(&self) -> af_providers::decision::DecisionTimeouts {
        af_providers::decision::DecisionTimeouts {
            connect: Duration::from_secs(self.decision_connect_timeout_seconds),
            physical: Duration::from_secs(self.decision_call_timeout_seconds),
        }
    }
}
