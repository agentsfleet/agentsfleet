//! Pool budgets resolve without a connection URL, before a command opens sockets.

use std::{num::ParseIntError, str::FromStr, time::Duration};

use af_core::env::EnvSource;
use garde::Validate;
use serde::Deserialize;

use super::DbRole;
use crate::{Result, error::ErrorKind};

/// File fields retain presence so omitted values can use existing environment inputs.
#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PoolOverrides {
    /// Maximum open sessions for this process and database role.
    pub max_connections: Option<u32>,
    /// Sessions warmed before traffic and retained while idle.
    pub min_connections: Option<u32>,
    /// Deadline for obtaining a pooled session, including a new handshake.
    pub acquire_timeout_ms: Option<u64>,
    /// Deadline for the direct startup connection probe.
    pub connect_timeout_ms: Option<u64>,
    /// Unused lifetime before the pool closes a session.
    pub idle_timeout_seconds: Option<u64>,
    /// Total lifetime before the pool replaces a session.
    pub max_lifetime_seconds: Option<u64>,
    /// Idle interval before checkout tests a session; zero tests every checkout.
    pub ping_after_idle_ms: Option<u64>,
}

/// The values a role takes when neither its file overrides nor the
/// environment name one: the deployment file's `[database]` section, or the
/// compiled defaults below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolDefaults {
    /// Maximum open sessions for this process and database role.
    pub max_connections: u32,
    /// Sessions warmed before traffic; `None` warms a quarter of whatever
    /// ceiling the role resolves to.
    pub min_connections: Option<u32>,
    /// Deadline for obtaining a pooled session, including a new handshake.
    pub acquire_timeout: Duration,
    /// Deadline for the direct startup connection probe.
    pub connect_timeout: Duration,
    /// Unused lifetime before the pool closes a session.
    pub idle_timeout: Duration,
    /// Total lifetime before the pool replaces a session.
    pub max_lifetime: Duration,
    /// Idle interval before checkout tests a session.
    pub ping_after_idle: Duration,
}

impl Default for PoolDefaults {
    fn default() -> Self {
        Self {
            max_connections: super::pool_size_default(),
            min_connections: None,
            acquire_timeout: super::ACQUIRE_TIMEOUT_DEFAULT,
            connect_timeout: super::CONNECT_TIMEOUT_DEFAULT,
            idle_timeout: crate::pool::IDLE_TIMEOUT,
            max_lifetime: crate::pool::MAX_LIFETIME,
            ping_after_idle: crate::pool::PING_AFTER_IDLE,
        }
    }
}

/// The most connections one Postgres server takes, whatever its
/// `max_connections` says (`MAX_BACKENDS`, 18 bits).
// limit: DB01
pub const POSTGRES_CONNECTIONS_MAX: u32 = 262_143;

/// Checked together after file and environment precedence has been applied.
#[derive(Debug, Clone, Copy, Validate)]
pub struct PoolSettings {
    #[garde(range(min = 1, max = POSTGRES_CONNECTIONS_MAX))]
    /// Maximum open sessions for this process and database role.
    pub max_connections: u32,
    #[garde(range(max = self.max_connections))]
    /// Sessions warmed before traffic and retained while idle.
    pub min_connections: u32,
    #[garde(range(min = 1))]
    /// Deadline for obtaining a pooled session, including a new handshake.
    pub acquire_timeout_ms: u64,
    #[garde(range(min = 1))]
    /// Deadline for the direct startup connection probe.
    pub connect_timeout_ms: u64,
    #[garde(range(min = 1, max = self.max_lifetime_seconds))]
    /// Unused lifetime before the pool closes a session.
    pub idle_timeout_seconds: u64,
    #[garde(range(min = 1))]
    /// Total lifetime before the pool replaces a session.
    pub max_lifetime_seconds: u64,
    #[garde(range(max = self.idle_timeout_seconds.saturating_mul(1000).saturating_sub(1)))]
    /// Idle interval before checkout tests a session; zero tests every checkout.
    pub ping_after_idle_ms: u64,
}

impl PoolSettings {
    /// Refuses a configured typo or impossible floor instead of silently changing it.
    ///
    /// # Errors
    /// Preserves numeric parsing and Garde field failures without retaining input values.
    pub fn resolve(
        env: &(impl EnvSource + ?Sized),
        role: DbRole,
        file: PoolOverrides,
    ) -> Result<garde::Valid<Self>> {
        Self::resolve_with(env, role, file, &PoolDefaults::default())
    }

    /// [`Self::resolve`] over a deployment's own defaults.
    ///
    /// Precedence, highest first: the role's file override, the role-scoped
    /// then the shared environment knob (`DATABASE_POOL_SIZE`,
    /// `DATABASE_MIN_POOL_SIZE`, `DATABASE_ACQUIRE_TIMEOUT_MS`), then
    /// `defaults`. With no warm floor named anywhere, a quarter of the
    /// resolved ceiling is warmed, so a deployment that only set
    /// `DATABASE_POOL_SIZE` keeps today's floor; a named default floor above
    /// that ceiling follows it down.
    ///
    /// # Errors
    /// Preserves numeric parsing and Garde field failures without retaining input values.
    pub fn resolve_with(
        env: &(impl EnvSource + ?Sized),
        role: DbRole,
        file: PoolOverrides,
        defaults: &PoolDefaults,
    ) -> Result<garde::Valid<Self>> {
        let max_connections = read(
            env,
            role,
            super::POOL_SIZE_KNOB,
            file.max_connections,
            defaults.max_connections,
        )?;
        let min_connections = read(
            env,
            role,
            super::MIN_POOL_SIZE_KNOB,
            file.min_connections,
            defaults.min_connections.map_or_else(
                || super::min_connections_default(max_connections),
                |floor| floor.min(max_connections),
            ),
        )?;
        let acquire_timeout_ms = read(
            env,
            role,
            super::ACQUIRE_TIMEOUT_KNOB,
            file.acquire_timeout_ms,
            millis(defaults.acquire_timeout),
        )?;
        Ok(garde::Unvalidated::new(Self {
            max_connections,
            min_connections,
            acquire_timeout_ms,
            connect_timeout_ms: file
                .connect_timeout_ms
                .unwrap_or_else(|| millis(defaults.connect_timeout)),
            idle_timeout_seconds: file
                .idle_timeout_seconds
                .unwrap_or(defaults.idle_timeout.as_secs()),
            max_lifetime_seconds: file
                .max_lifetime_seconds
                .unwrap_or(defaults.max_lifetime.as_secs()),
            ping_after_idle_ms: file
                .ping_after_idle_ms
                .unwrap_or_else(|| millis(defaults.ping_after_idle)),
        })
        .validate()
        .map_err(|source| ErrorKind::InvalidPoolBudget { source })?)
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn read<T: FromStr<Err = ParseIntError>>(
    env: &(impl EnvSource + ?Sized),
    role: DbRole,
    base: &str,
    file: Option<T>,
    default: T,
) -> Result<T> {
    if let Some(value) = file {
        return Ok(value);
    }
    let scoped = format!("{base}{}", role.knob_suffix());
    let selected = env
        .get(&scoped)
        .map(|value| (scoped, value))
        .or_else(|| env.get(base).map(|value| (base.to_owned(), value)));
    selected.map_or(Ok(default), |(knob, raw)| {
        raw.trim().parse().map_err(|source| {
            ErrorKind::InvalidPoolNumber {
                knob: knob.into(),
                source,
            }
            .into()
        })
    })
}
