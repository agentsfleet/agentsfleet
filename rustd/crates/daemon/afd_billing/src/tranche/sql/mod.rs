//! Statements for credit-tranche leasing, per-attempt holds, and release.

pub(super) const LEASE_TRANCHE: &str = include_str!("lease_tranche.sql");
pub(super) const RESERVE_HOLD: &str = include_str!("reserve_hold.sql");
pub(super) const ATTEMPT_HOLD_HEADROOM: &str = include_str!("attempt_hold_headroom.sql");
pub(super) const MARK_TRANCHE_DEPLETED: &str = include_str!("mark_tranche_depleted.sql");
pub(super) const RELEASE_TRANCHE: &str = include_str!("release_tranche.sql");
pub(super) const MARK_HOLD_SETTLED: &str = include_str!("mark_hold_settled.sql");
pub(super) const RELEASE_HOLD_IMMEDIATE: &str = include_str!("release_hold_immediate.sql");
