//! Replica-local tranche state and SQL projection row types.

use af_core::id::Uuid7;
use af_observability::metrics::label::billing::TrancheTier;
use jiff::Timestamp;

/// One replica-local leased credit bucket.
#[derive(Debug, Clone)]
pub(super) struct LocalTranche {
    pub(super) id: Uuid7,
    pub(super) leased_nanos: i64,
    pub(super) consumed_nanos: i64,
    pub(super) expires_at: Timestamp,
}

impl LocalTranche {
    pub(super) const fn remaining(&self) -> i64 {
        self.leased_nanos.saturating_sub(self.consumed_nanos)
    }

    pub(super) fn is_live(&self, now: Timestamp) -> bool {
        now < self.expires_at
    }
}

#[derive(sqlx::FromRow)]
pub(super) struct LeaseRow {
    pub(super) wallet_found: bool,
    pub(super) leased: bool,
    pub(super) tier: Option<String>,
    pub(super) leased_nanos: i64,
    pub(super) expires_at: Option<jiff_sqlx::Timestamp>,
    pub(super) available_before: i64,
}

#[derive(sqlx::FromRow)]
pub(super) struct HoldRow {
    pub(super) wallet_found: bool,
    pub(super) admitted: bool,
    pub(super) newly_held: bool,
    #[expect(
        dead_code,
        reason = "returned for diagnostic parity with reserve_hold.sql"
    )]
    pub(super) held_nanos: i64,
    pub(super) available_before: i64,
}

#[derive(sqlx::FromRow)]
pub(super) struct ReleaseRow {
    pub(super) released: bool,
    pub(super) tier: Option<String>,
    #[expect(
        dead_code,
        reason = "returned for diagnostic parity with release_tranche.sql"
    )]
    pub(super) unused_nanos: i64,
}

pub(super) fn parse_tier(stored: Option<&str>) -> Option<TrancheTier> {
    match stored {
        Some(value) if value == TrancheTier::High.as_str() => Some(TrancheTier::High),
        Some(value) if value == TrancheTier::Mid.as_str() => Some(TrancheTier::Mid),
        Some(value) if value == TrancheTier::Hold.as_str() => Some(TrancheTier::Hold),
        _ => None,
    }
}
