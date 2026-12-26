//! `[database]`: the pool every role starts from, and the migration pool + lock.

use garde::Validate;
use serde::Deserialize;

use super::{mins, seconds, secs};

/// The pool settings below are defaults: `DATABASE_POOL_SIZE`,
/// `DATABASE_MIN_POOL_SIZE` and their `_API` / `_MIGRATOR` forms still
/// override `max_connections` and `min_connections`, because deployments set
/// them, and a `[database.api]` or `[database.migration]` value overrides both.
#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Database {
    #[garde(skip)]
    pub api: afd_db::config::PoolOverrides,
    #[garde(dive)]
    pub migration: Migration,
    /// Connections this daemon may hold, up to the most Postgres itself takes.
    // limit: DB01
    #[garde(range(min = 1, max = afd_db::config::POSTGRES_CONNECTIONS_MAX))]
    pub max_connections: u32,
    /// Connections kept open so the first requests after idle are fast.
    /// Unset, a quarter of the resolved ceiling: 5 of the default 20.
    #[garde(inner(range(min = 1, max = self.max_connections)))]
    pub min_connections: Option<u32>,
    /// How long a request waits for a free connection before failing.
    #[garde(range(min = 1))]
    pub acquire_timeout_seconds: u32,
    /// How long opening a new connection may take.
    #[garde(range(min = 1))]
    pub connect_timeout_seconds: u32,
    /// An unused connection is closed after this.
    #[garde(range(min = 1))]
    pub idle_timeout_minutes: u32,
    /// Every connection is replaced after this, so a failover is picked up.
    #[garde(range(min = 1))]
    pub max_connection_lifetime_minutes: u32,
}

impl Default for Database {
    fn default() -> Self {
        let pool = afd_db::config::PoolDefaults::default();
        Self {
            api: afd_db::config::PoolOverrides::default(),
            migration: Migration::default(),
            max_connections: pool.max_connections,
            min_connections: pool.min_connections,
            acquire_timeout_seconds: seconds(pool.acquire_timeout),
            connect_timeout_seconds: seconds(pool.connect_timeout),
            idle_timeout_minutes: seconds(pool.idle_timeout) / 60,
            max_connection_lifetime_minutes: seconds(pool.max_lifetime) / 60,
        }
    }
}

impl Database {
    /// The pool defaults the role overrides and the environment sit above.
    pub(in crate::config) fn pool_defaults(&self) -> afd_db::config::PoolDefaults {
        afd_db::config::PoolDefaults {
            max_connections: self.max_connections,
            min_connections: self.min_connections,
            acquire_timeout: secs(self.acquire_timeout_seconds),
            connect_timeout: secs(self.connect_timeout_seconds),
            idle_timeout: mins(self.idle_timeout_minutes),
            max_lifetime: mins(self.max_connection_lifetime_minutes),
            ..afd_db::config::PoolDefaults::default()
        }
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
