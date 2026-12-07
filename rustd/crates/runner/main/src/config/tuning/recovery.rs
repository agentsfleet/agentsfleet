//! Checkpoint transfer and context compaction tuning sections.

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

use super::MIB;

/// Plaintext MiB in one full checkpoint chunk object (`8 MiB`).
const CHUNK_MIB: u64 = af_wire::durable_task::CHECKPOINT_OBJECT_BYTES / MIB;
/// Per-object ciphertext framing overhead above plaintext chunk size.
const OBJECT_OVERHEAD: u64 = afr_supervisor::config::RecoveryTuning::MAX_OBJECT_BYTES
    - af_wire::durable_task::CHECKPOINT_OBJECT_BYTES;

/// `[recovery]`: presigned checkpoint transfer and pin renewal tuning.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct RecoverySection {
    /// Per-object presigned PUT/GET request timeout, in seconds.
    #[garde(range(min = 1, max = 3_600))]
    pub transfer_timeout_seconds: u64,
    /// Per-object presigned PUT/GET TCP/TLS connect timeout, in seconds.
    #[garde(range(min = 1, max = self.transfer_timeout_seconds))]
    pub transfer_connect_timeout_seconds: u64,
    /// Concurrent presigned object PUT fan-out per capture.
    #[garde(range(min = 1, max = 64))]
    pub upload_concurrency: usize,
    /// Plaintext MiB ceiling buffered in one sealed upload batch (`>= 8`).
    #[garde(range(min = CHUNK_MIB, max = 1_024))]
    pub upload_batch_mib: u64,
    /// Concurrent presigned object GET fan-out and restore window size.
    #[garde(range(min = 1, max = 64))]
    pub download_concurrency: usize,
    /// Remaining pin TTL triggering proactive renewal, in seconds.
    #[garde(range(min = 1, max = 3_600))]
    pub pin_renew_lead_seconds: u64,
}

impl Default for RecoverySection {
    fn default() -> Self {
        let d = afr_supervisor::config::RecoveryTuning::DEFAULT;
        Self {
            transfer_timeout_seconds: d.transfer_timeout.as_secs(),
            transfer_connect_timeout_seconds: d.transfer_connect_timeout.as_secs(),
            upload_concurrency: d.upload_concurrency,
            upload_batch_mib: (d.upload_concurrency as u64).saturating_mul(CHUNK_MIB),
            download_concurrency: d.download_concurrency,
            pin_renew_lead_seconds: d.pin_renew_lead.as_secs(),
        }
    }
}

impl RecoverySection {
    /// Converts validated TOML settings into supervisor recovery bounds.
    pub(in crate::config) fn tuning(&self) -> afr_supervisor::config::RecoveryTuning {
        let chunks = self.upload_batch_mib.div_ceil(CHUNK_MIB).max(1);
        let upload_batch_bytes = self
            .upload_batch_mib
            .saturating_mul(MIB)
            .saturating_add(chunks.saturating_mul(OBJECT_OVERHEAD));
        afr_supervisor::config::RecoveryTuning {
            transfer_timeout: Duration::from_secs(self.transfer_timeout_seconds),
            transfer_connect_timeout: Duration::from_secs(self.transfer_connect_timeout_seconds),
            upload_concurrency: self.upload_concurrency,
            upload_batch_bytes,
            download_concurrency: self.download_concurrency,
            pin_renew_lead: Duration::from_secs(self.pin_renew_lead_seconds),
        }
    }
}

/// `[context]`: context compaction window and summary limits.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct ContextSection {
    /// Safe physical context window fill ceiling in percent (`91..=99`).
    #[garde(range(min = 91, max = 99))]
    pub safe_percent: u32,
    /// Trailing source groups retained uncompacted verbatim.
    #[garde(range(min = 1, max = 64))]
    pub retain_recent_groups: usize,
    /// Maximum output tokens requested for compaction summaries.
    #[garde(range(min = 1, max = 65_536))]
    pub summary_output_tokens: u32,
    /// Maximum decoded compaction summary size in UTF-8 bytes.
    #[garde(range(min = 1, max = afr_agent::ContextLimits::DEFAULT.summary_max_bytes))]
    pub summary_max_bytes: usize,
}

impl Default for ContextSection {
    fn default() -> Self {
        let d = afr_agent::ContextLimits::DEFAULT;
        Self {
            safe_percent: d.safe_percent,
            retain_recent_groups: d.retain_recent_groups,
            summary_output_tokens: d.summary_output_tokens,
            summary_max_bytes: d.summary_max_bytes,
        }
    }
}

impl ContextSection {
    /// Converts validated TOML settings into agent context compaction limits.
    pub(in crate::config) const fn limits(&self) -> afr_agent::ContextLimits {
        afr_agent::ContextLimits {
            safe_percent: self.safe_percent,
            retain_recent_groups: self.retain_recent_groups,
            summary_output_tokens: self.summary_output_tokens,
            summary_max_bytes: self.summary_max_bytes,
        }
    }
}
