//! Configuration for credit tranches, per-attempt holds, and async settlement.

use std::time::Duration;

/// Default high-balance threshold (\$100 in nanodollars).
pub const DEFAULT_TRANCHE_HIGH_THRESHOLD_NANOS: i64 = 100_000_000_000;
/// Default high-tier tranche size (\$5 in nanodollars).
pub const DEFAULT_TRANCHE_HIGH_SIZE_NANOS: i64 = 5_000_000_000;
/// Default mid-balance threshold (\$10 in nanodollars).
pub const DEFAULT_TRANCHE_MID_THRESHOLD_NANOS: i64 = 10_000_000_000;
/// Default mid-tier tranche size (\$1 in nanodollars).
pub const DEFAULT_TRANCHE_MID_SIZE_NANOS: i64 = 1_000_000_000;
/// Default per-attempt credit hold size for low-balance wallets (\$0.25 in nanodollars).
pub const DEFAULT_CREDIT_HOLD_SIZE_NANOS: i64 = 250_000_000;
/// Default credit-tranche lease Time-to-Live (TTL), in seconds.
pub const DEFAULT_TRANCHE_TTL_SECONDS: u32 = 30;
/// Default asynchronous billing settler interval.
pub const DEFAULT_SETTLER_INTERVAL: Duration = Duration::from_secs(2);
/// Default per-attempt credit hold backstop TTL, in seconds.
pub const DEFAULT_HOLD_TTL_SECONDS: u32 = 300;

/// Tunable credit-tranche and async billing settlement parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrancheConfig {
    /// Available balance at or above this leases `high_size_nanodollars` tranches.
    pub high_threshold_nanodollars: i64,
    /// Tranche lease size for high-balance accounts.
    pub high_size_nanodollars: i64,
    /// Available balance at or above this (and below high) leases `mid_size_nanodollars`.
    pub mid_threshold_nanodollars: i64,
    /// Tranche lease size for mid-balance accounts.
    pub mid_size_nanodollars: i64,
    /// Per-attempt hold size for accounts below `mid_threshold_nanodollars`.
    pub credit_hold_size_nanodollars: i64,
    /// How long an active tranche lease lives before a crashed replica's reserve expires.
    pub tranche_ttl: Duration,
    /// Cadence of the asynchronous billing settler loop.
    pub settler_interval: Duration,
}

impl Default for TrancheConfig {
    fn default() -> Self {
        Self {
            high_threshold_nanodollars: DEFAULT_TRANCHE_HIGH_THRESHOLD_NANOS,
            high_size_nanodollars: DEFAULT_TRANCHE_HIGH_SIZE_NANOS,
            mid_threshold_nanodollars: DEFAULT_TRANCHE_MID_THRESHOLD_NANOS,
            mid_size_nanodollars: DEFAULT_TRANCHE_MID_SIZE_NANOS,
            credit_hold_size_nanodollars: DEFAULT_CREDIT_HOLD_SIZE_NANOS,
            tranche_ttl: Duration::from_secs(u64::from(DEFAULT_TRANCHE_TTL_SECONDS)),
            settler_interval: DEFAULT_SETTLER_INTERVAL,
        }
    }
}
