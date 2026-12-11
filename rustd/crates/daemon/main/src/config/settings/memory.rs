//! `[memory.hybrid]` — optional native Postgres `pgvector` + `GIN` semantic
//! memory settings (`M269_001`).

use std::time::Duration;

use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, DEFAULT_OPENAI_BASE_URL,
};
use garde::Validate;
use serde::Deserialize;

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
    #[garde(length(max = 512))]
    pub openai_base_url: String,
    #[garde(length(max = 128))]
    pub llm_model: String,
    #[garde(length(max = 128))]
    pub embed_model: String,
    #[garde(range(min = 50, max = 30_000))]
    pub seed_timeout_ms: u64,
    #[garde(range(min = 100, max = 60_000))]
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
            seed_timeout_ms: 500,
            recall_timeout_ms: 3_000,
            ingest_timeout_ms: 15_000,
        }
    }
}

impl HybridMemorySettings {
    /// Deadline for run-start semantic seeding (`Down::Run`).
    #[must_use]
    pub(crate) const fn seed_timeout(&self) -> Duration {
        Duration::from_millis(self.seed_timeout_ms)
    }

    /// Deadline for mid-run `memory_recall` queries.
    #[must_use]
    pub(crate) const fn recall_timeout(&self) -> Duration {
        Duration::from_millis(self.recall_timeout_ms)
    }

    /// Deadline for async turn-settle extraction calls.
    #[must_use]
    pub(crate) const fn ingest_timeout(&self) -> Duration {
        Duration::from_millis(self.ingest_timeout_ms)
    }
}
