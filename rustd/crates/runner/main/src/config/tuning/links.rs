//! The runner's calls out: model providers, tool egress, the daemon and
//! traces.

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

use super::{ACTIVITY_BATCHES_MIN, KIB, MIB_USIZE};

/// Calls to model providers.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct ProviderTuning {
    /// How long connecting to a provider for a decision call may take.
    #[garde(range(min = 1))]
    pub decision_connect_timeout_seconds: u64,
    /// How long one decision call may take, its whole reply included.
    #[garde(range(min = 1))]
    pub decision_call_timeout_seconds: u64,
    /// How long a token-count call may take.
    #[garde(range(min = 1))]
    pub token_count_timeout_seconds: u64,
    /// Largest token-count reply accepted.
    #[garde(range(min = 1))]
    pub max_token_count_reply_kib: usize,
}

impl Default for ProviderTuning {
    fn default() -> Self {
        let decision = af_providers::decision::DecisionTimeouts::DEFAULT;
        let inference = af_providers::settings::Timeouts::DEFAULT;
        Self {
            decision_connect_timeout_seconds: decision.connect.as_secs(),
            decision_call_timeout_seconds: decision.physical.as_secs(),
            token_count_timeout_seconds: inference.count().as_secs(),
            max_token_count_reply_kib: inference.count_reply_bytes() / KIB,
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

    /// `timeouts`, a native token count bounded as this section says.
    pub(in crate::config) const fn counting(
        &self,
        timeouts: af_providers::settings::Timeouts,
    ) -> af_providers::settings::Timeouts {
        timeouts.with_count(
            Duration::from_secs(self.token_count_timeout_seconds),
            self.max_token_count_reply_kib.saturating_mul(KIB),
        )
    }
}

/// Outbound HTTP from tools.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct EgressTuning {
    /// How long connecting may take; no longer than a whole request.
    #[garde(range(min = 1, max = self.request_timeout_seconds))]
    pub connect_timeout_seconds: u64,
    /// How long one request may take.
    #[garde(range(min = 1))]
    pub request_timeout_seconds: u64,
    /// Redirects followed before giving up, up to the Fetch standard ceiling.
    #[garde(range(min = 1, max = af_egress::redirect::MAX_REDIRECTS))]
    pub max_redirects: u8,
    /// Memory the matcher that masks a redirect's secrets in its response may
    /// build; past it the response is refused.
    #[garde(range(min = 1))]
    pub max_secret_mask_mib: usize,
}

impl Default for EgressTuning {
    fn default() -> Self {
        let limits = af_egress::Limits::DEFAULT;
        Self {
            connect_timeout_seconds: limits.connect_timeout.as_secs(),
            request_timeout_seconds: limits.request_timeout.as_secs(),
            max_redirects: limits.max_redirects,
            max_secret_mask_mib: limits.mask_matcher_bytes / MIB_USIZE,
        }
    }
}

impl EgressTuning {
    /// The bounds every egress request is held to.
    pub(in crate::config) const fn limits(&self) -> af_egress::Limits {
        af_egress::Limits {
            connect_timeout: Duration::from_secs(self.connect_timeout_seconds),
            request_timeout: Duration::from_secs(self.request_timeout_seconds),
            max_redirects: self.max_redirects,
            mask_matcher_bytes: self.max_secret_mask_mib.saturating_mul(MIB_USIZE),
        }
    }
}

/// This runner's link to `agentsfleetd`.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct DaemonTuning {
    /// How long one call to the daemon may take; longer than the daemon's
    /// own message deadline.
    #[garde(range(min = afr_supervisor::config::CALL_TIMEOUT_MIN_SECONDS))]
    pub call_timeout_seconds: u64,
    /// Activity updates held while the daemon is busy.
    #[garde(range(min = ACTIVITY_BATCHES_MIN))]
    pub max_activity_batches_held: usize,
    /// Largest held activity batch.
    #[garde(range(min = 1))]
    pub max_activity_batch_kib: usize,
}

impl Default for DaemonTuning {
    fn default() -> Self {
        let tuning = afr_supervisor::config::Tuning::DEFAULT;
        Self {
            call_timeout_seconds: tuning.call_timeout.as_secs(),
            max_activity_batches_held: tuning.activity_batches_held,
            max_activity_batch_kib: tuning.activity_batch_bytes / KIB,
        }
    }
}

/// Traces.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct TelemetryTuning {
    /// Traces kept per run.
    #[garde(range(min = 1))]
    pub max_spans_per_run: u32,
}

impl Default for TelemetryTuning {
    fn default() -> Self {
        Self {
            max_spans_per_run: afr_telemetry::MAX_RUN_SPANS,
        }
    }
}
