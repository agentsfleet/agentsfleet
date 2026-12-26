//! `[memory.hybrid]` — optional native Postgres `pgvector` + `GIN` semantic
//! memory settings.

use std::time::Duration;

use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, DEFAULT_OPENAI_BASE_URL,
};
use afd_memory::{DEFAULT_INGEST_TIMEOUT, DEFAULT_RECALL_TIMEOUT};
use garde::Validate;
use serde::Deserialize;

/// The longest a lookup may wait for the provider. The runner gives up its
/// whole call after 20 s, and a lookup the provider did not answer still runs
/// the full-text search, which Postgres ends after 5 s.
// limit: ME01
const RECALL_TIMEOUT_MAX: Duration = Duration::from_secs(15);

/// `[memory]` deployment settings.
#[derive(Debug, Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Memory {
    /// `[memory.hybrid]` native Postgres `pgvector` + `GIN` semantic memory settings.
    #[garde(dive)]
    pub hybrid: HybridMemorySettings,
}

/// `[memory.hybrid]` settings in `agentsfleetd.toml`.
#[derive(Debug, Clone, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct HybridMemorySettings {
    #[garde(custom(validate_openai_base_url))]
    pub openai_base_url: String,
    #[garde(length(min = 1))]
    pub llm_model: String,
    #[garde(length(min = 1))]
    pub embed_model: String,
    #[garde(range(min = 100, max = millis(RECALL_TIMEOUT_MAX)))]
    pub recall_timeout_ms: u64,
    #[garde(range(min = 500, max = 120_000))]
    pub ingest_timeout_ms: u64,
}

impl Default for HybridMemorySettings {
    fn default() -> Self {
        Self {
            openai_base_url: DEFAULT_OPENAI_BASE_URL.to_owned(),
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
            recall_timeout_ms: millis(DEFAULT_RECALL_TIMEOUT),
            ingest_timeout_ms: millis(DEFAULT_INGEST_TIMEOUT),
        }
    }
}

impl HybridMemorySettings {
    /// Deadline for mid-run `memory_recall` queries.
    #[must_use]
    pub(crate) const fn recall_timeout(&self) -> Duration {
        Duration::from_millis(self.recall_timeout_ms)
    }

    /// Deadline of each provider call that draws memories from a settled turn.
    #[must_use]
    pub(crate) const fn ingest_timeout(&self) -> Duration {
        Duration::from_millis(self.ingest_timeout_ms)
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom validator signature takes &Context"
)]
fn validate_openai_base_url(raw: &str, &(): &()) -> garde::Result {
    crate::config::urls::public(raw)
}
