//! `[database]`: the API and migration pool overrides plus migration lock retries.

use garde::Validate;
use serde::Deserialize;

/// Per-role database pool overrides (`[database.api]` and `[database.migration]`).
#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Database {
    #[garde(skip)]
    pub api: afd_db::config::PoolOverrides,
    #[garde(dive)]
    pub migration: Migration,
}

impl Database {
    /// Compiled pool defaults that per-role overrides and environment knobs sit above.
    pub(in crate::config) fn pool_defaults() -> afd_db::config::PoolDefaults {
        afd_db::config::PoolDefaults::default()
    }
}

/// `[database.migration]`: migrator session pool overrides and lock contention retries.
#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Migration {
    #[garde(skip)]
    pub max_connections: Option<u32>,
    #[garde(skip)]
    pub min_connections: Option<u32>,
    #[garde(skip)]
    pub acquire_timeout_ms: Option<u64>,
    #[garde(skip)]
    pub connect_timeout_ms: Option<u64>,
    #[garde(skip)]
    pub idle_timeout_seconds: Option<u64>,
    #[garde(skip)]
    pub max_lifetime_seconds: Option<u64>,
    #[garde(skip)]
    pub ping_after_idle_ms: Option<u64>,
    #[garde(range(min = 1))]
    pub lock_max_attempts: u32,
    #[garde(range(min = 1))]
    pub lock_retry_interval_ms: u64,
}

impl Migration {
    pub(in crate::config) fn pool_overrides(&self) -> afd_db::config::PoolOverrides {
        afd_db::config::PoolOverrides {
            max_connections: self.max_connections,
            min_connections: self.min_connections,
            acquire_timeout_ms: self.acquire_timeout_ms,
            connect_timeout_ms: self.connect_timeout_ms,
            idle_timeout_seconds: self.idle_timeout_seconds,
            max_lifetime_seconds: self.max_lifetime_seconds,
            ping_after_idle_ms: self.ping_after_idle_ms,
        }
    }
}

impl Default for Migration {
    fn default() -> Self {
        Self {
            max_connections: None,
            min_connections: None,
            acquire_timeout_ms: None,
            connect_timeout_ms: None,
            idle_timeout_seconds: None,
            max_lifetime_seconds: None,
            ping_after_idle_ms: None,
            // limit: DB06
            lock_max_attempts: 30,
            // limit: DB06
            lock_retry_interval_ms: 1000,
        }
    }
}
