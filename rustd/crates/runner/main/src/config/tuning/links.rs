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
    /// Maximum attempts for a durable-task decision call (1 initial, plus at most
    /// 1 retry enforced by Postgres `runner.decision_calls.attempt_number <= 1`).
    #[garde(range(min = 1, max = afr_supervisor::config::DECISION_MAX_ATTEMPTS))]
    pub decision_max_attempts: usize,
    /// Default fallback backoff in milliseconds after a decision 429/529.
    #[garde(range(min = 1, max = 30_000))]
    pub decision_retry_backoff_ms: u64,
    /// Output token cap for semantic evidence summary calls.
    #[garde(range(min = 1, max = 65_536))]
    pub evidence_summary_max_tokens: u32,
    /// Timeout in seconds for semantic evidence summary calls.
    #[garde(range(min = 1, max = 600))]
    pub evidence_summary_timeout_seconds: u64,
    /// How long a token-count call may take.
    #[garde(range(min = 1))]
    pub token_count_timeout_seconds: u64,
    /// Largest token-count reply accepted.
    #[garde(range(min = 1))]
    pub max_token_count_reply_kib: usize,
    /// Local fill percent triggering native provider token confirmation.
    #[garde(range(min = 1, max = 100))]
    pub token_count_confirm_percent: u64,
}

impl Default for ProviderTuning {
    fn default() -> Self {
        let decision = af_providers::decision::DecisionTimeouts::DEFAULT;
        let inference = af_providers::settings::Timeouts::DEFAULT;
        let evidence = afr_agent::EvidenceLimits::DEFAULT;
        Self {
            decision_connect_timeout_seconds: decision.connect.as_secs(),
            decision_call_timeout_seconds: decision.physical.as_secs(),
            decision_max_attempts: afr_supervisor::config::DECISION_MAX_ATTEMPTS,
            decision_retry_backoff_ms: u64::try_from(
                afr_supervisor::config::DECISION_RETRY_BACKOFF.as_millis(),
            )
            .unwrap_or(u64::MAX),
            evidence_summary_max_tokens: evidence.max_tokens,
            evidence_summary_timeout_seconds: evidence.timeout.as_secs(),
            token_count_timeout_seconds: inference.count().as_secs(),
            max_token_count_reply_kib: inference.count_reply_bytes() / KIB,
            token_count_confirm_percent: inference.count_confirm_percent(),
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

    /// Evidence summary limits applied by `afr_agent`.
    pub(in crate::config) const fn evidence(&self) -> afr_agent::EvidenceLimits {
        afr_agent::EvidenceLimits {
            max_tokens: self.evidence_summary_max_tokens,
            timeout: Duration::from_secs(self.evidence_summary_timeout_seconds),
        }
    }

    /// `timeouts`, a native token count bounded as this section says.
    pub(in crate::config) const fn counting(
        &self,
        timeouts: af_providers::settings::Timeouts,
    ) -> af_providers::settings::Timeouts {
        timeouts
            .with_count(
                Duration::from_secs(self.token_count_timeout_seconds),
                self.max_token_count_reply_kib.saturating_mul(KIB),
            )
            .with_count_confirm_percent(self.token_count_confirm_percent)
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom validator signature takes &Context"
)]
fn valid_host_subnet(raw: &str, (): &()) -> garde::Result {
    afr_engine_firecracker::parse_host_subnet_cidr(raw)
        .map(drop)
        .map_err(garde::Error::new)
}

/// Outbound HTTP from tools and host-side sandbox egress subnet.
#[derive(Debug, Clone, Deserialize, Validate)]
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
    /// Maximum outbound HTTP response body read and masked, in MiB.
    #[garde(range(min = 1, max = 64))]
    pub max_response_mib: usize,
    /// Pre-expiry secret refresh lead in seconds (`>= request_timeout_seconds`).
    #[garde(range(min = self.request_timeout_seconds, max = 3_600))]
    pub credential_refresh_margin_seconds: u64,
    /// Host-side `/16` IPv4 veth subnet for sandbox egress (e.g. `10.69.0.0/16`).
    #[garde(custom(valid_host_subnet))]
    pub host_subnet_cidr: String,
}

impl Default for EgressTuning {
    fn default() -> Self {
        let limits = af_egress::Limits::DEFAULT;
        Self {
            connect_timeout_seconds: limits.connect_timeout.as_secs(),
            request_timeout_seconds: limits.request_timeout.as_secs(),
            max_redirects: limits.max_redirects,
            max_secret_mask_mib: limits.mask_matcher_bytes / MIB_USIZE,
            max_response_mib: limits.max_response_bytes / MIB_USIZE,
            credential_refresh_margin_seconds: limits.credential_refresh_margin.as_secs(),
            host_subnet_cidr: afr_engine_firecracker::HOST_SUBNET_CIDR.to_owned(),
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
            max_response_bytes: self.max_response_mib.saturating_mul(MIB_USIZE),
            credential_refresh_margin: Duration::from_secs(self.credential_refresh_margin_seconds),
        }
    }

    /// Validated first two IPv4 octets of `host_subnet_cidr`.
    pub(in crate::config) fn host_subnet(&self) -> [u8; 2] {
        afr_engine_firecracker::parse_host_subnet_cidr(&self.host_subnet_cidr)
            .unwrap_or(afr_engine_firecracker::HOST_SUBNET_OCTETS)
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
    /// Partial live-tail batch flush interval, in milliseconds.
    #[garde(range(min = 1, max = 60_000))]
    pub activity_flush_interval_ms: u64,
    /// Post-settlement live-tail drain deadline, in seconds.
    #[garde(range(min = 1, max = 300))]
    pub activity_drain_timeout_seconds: u64,
    /// How long HTTP/3 is skipped after failing while HTTP/2 connects.
    #[garde(range(min = 1))]
    pub http3_skip_seconds: u64,
    /// Largest QUIC UDP payload this runner tells the daemon it accepts.
    #[garde(range(min = af_stream::DatagramLimit::MIN_BYTES, max = af_stream::DatagramLimit::MAX_BYTES))]
    pub max_udp_payload_bytes: Option<usize>,
    /// Duplex frame-buffer budgets for the runner's control and data streams.
    #[garde(dive)]
    pub stream: StreamTuning,
}

/// `[daemon.stream]`: duplex control and data frame buffer budgets.
#[derive(Debug, Default, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct StreamTuning {
    #[garde(dive)]
    pub control: ControlBufferTuning,
    #[garde(dive)]
    pub data: DataBufferTuning,
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct ControlBufferTuning {
    #[garde(range(min = af_stream::MemoryLimits::MIN_CONTROL_BUFFER_BYTES, max = af_stream::MemoryLimits::MAX_BUFFER_BYTES))]
    pub max_buffered_bytes: Option<usize>,
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct DataBufferTuning {
    #[garde(range(min = af_stream::MemoryLimits::MIN_DATA_BUFFER_BYTES, max = af_stream::MemoryLimits::MAX_BUFFER_BYTES))]
    pub max_buffered_bytes: Option<usize>,
}

impl Default for DaemonTuning {
    fn default() -> Self {
        let tuning = afr_supervisor::config::Tuning::DEFAULT;
        Self {
            call_timeout_seconds: tuning.call_timeout.as_secs(),
            max_activity_batches_held: tuning.activity_batches_held,
            max_activity_batch_kib: tuning.activity_batch_bytes / KIB,
            activity_flush_interval_ms: u64::try_from(tuning.activity_flush_interval.as_millis())
                .unwrap_or(u64::MAX),
            activity_drain_timeout_seconds: tuning.activity_drain_timeout.as_secs(),
            http3_skip_seconds: tuning.http3_skip.as_secs(),
            max_udp_payload_bytes: None,
            stream: StreamTuning::default(),
        }
    }
}

impl DaemonTuning {
    /// Validated duplex frame-buffer limits for this runner's stream.
    pub(in crate::config) fn frame_memory(&self) -> af_stream::MemoryLimits {
        let defaults = af_stream::MemoryLimits::DEFAULT;
        let control = self
            .stream
            .control
            .max_buffered_bytes
            .unwrap_or_else(|| defaults.control_bytes());
        let data = self
            .stream
            .data
            .max_buffered_bytes
            .unwrap_or_else(|| defaults.data_bytes());
        af_stream::MemoryLimits::new(control, data).unwrap_or(defaults)
    }
}

/// Traces and OTLP pipeline batching.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct TelemetryTuning {
    /// Traces kept per run.
    #[garde(range(min = 1))]
    pub max_spans_per_run: u32,
    /// Spans the runner exports per monotonic second.
    #[garde(range(min = 1))]
    pub max_spans_per_second: u32,
    /// OTLP batching and export cadence settings.
    #[garde(dive)]
    pub otlp: af_otlp::PipelineSettings,
}

impl Default for TelemetryTuning {
    fn default() -> Self {
        Self {
            max_spans_per_run: afr_telemetry::MAX_RUN_SPANS,
            max_spans_per_second: afr_telemetry::RUNNER_SPANS_PER_SECOND,
            otlp: af_otlp::PipelineSettings::default(),
        }
    }
}

impl TelemetryTuning {
    /// Per-run and per-second span budgets enforced by the runner sampler.
    pub(in crate::config) const fn span_limits(&self) -> afr_telemetry::budget::Limits {
        afr_telemetry::budget::Limits {
            per_run: self.max_spans_per_run,
            per_second: self.max_spans_per_second,
        }
    }
}
