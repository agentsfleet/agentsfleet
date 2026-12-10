//! `[memory.mem0]` — optional self-hosted Mem0 semantic memory backend (`M269_001`).

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

/// `[memory]` deployment settings.
#[derive(Debug, Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Memory {
    /// `[memory.mem0]` self-hosted Mem0 HTTP client settings.
    #[garde(dive)]
    pub mem0: Mem0Settings,
}

/// `[memory.mem0]` settings in `agentsfleetd.toml`.
#[derive(Debug, Clone, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Mem0Settings {
    #[garde(skip)]
    pub enabled: bool,
    #[garde(length(max = 512))]
    pub base_url: String,
    #[garde(length(max = 128))]
    pub api_key_secret_name: String,
    #[garde(range(min = 50, max = 30_000))]
    pub seed_timeout_ms: u64,
    #[garde(range(min = 100, max = 60_000))]
    pub recall_timeout_ms: u64,
    #[garde(range(min = 500, max = 120_000))]
    pub ingest_timeout_ms: u64,
}

impl Default for Mem0Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            api_key_secret_name: "mem0".to_owned(),
            seed_timeout_ms: 500,
            recall_timeout_ms: 3_000,
            ingest_timeout_ms: 15_000,
        }
    }
}

impl Mem0Settings {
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
