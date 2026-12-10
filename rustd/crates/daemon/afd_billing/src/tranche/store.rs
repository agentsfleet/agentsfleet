//! Replica-local tranche state and SQL projection row types.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use af_core::id::Uuid7;
use af_observability::metrics::label::billing::TrancheTier;
use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::sync::Mutex as AsyncMutex;

/// Per-tenant async lock map keyed by tenant ID.
pub(super) type TenantLocks = Mutex<HashMap<Uuid7, Arc<AsyncMutex<()>>>>;

/// Drops an idle per-tenant lock entry from the map when the last waiter leaves.
pub(super) struct TenantLock {
    tenant: Uuid7,
    mutex: Arc<AsyncMutex<()>>,
    locks: Weak<TenantLocks>,
}

impl TenantLock {
    pub(super) fn acquire(locks: &Arc<TenantLocks>, tenant: &Uuid7) -> Self {
        let mutex = {
            let mut map = locks.lock();
            Arc::clone(
                map.entry(tenant.clone())
                    .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
            )
        };
        Self {
            tenant: tenant.clone(),
            mutex,
            locks: Arc::downgrade(locks),
        }
    }

    pub(super) async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.mutex.lock().await
    }
}

impl Drop for TenantLock {
    fn drop(&mut self) {
        if let Some(locks) = self.locks.upgrade() {
            let mut map = locks.lock();
            if map
                .get(&self.tenant)
                .is_some_and(|entry| Arc::strong_count(entry) == 2)
            {
                map.remove(&self.tenant);
            }
        }
    }
}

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

impl LeaseRow {
    pub(super) const fn unleased(available_before: i64) -> Self {
        Self {
            wallet_found: true,
            leased: false,
            tier: None,
            leased_nanos: 0,
            expires_at: None,
            available_before,
        }
    }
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

#[derive(sqlx::FromRow)]
pub(super) struct AttemptHoldRow {
    pub(super) available_nanos: i64,
    pub(super) held_nanos: i64,
    pub(super) queued_nanos: i64,
    pub(super) has_events: bool,
}

impl AttemptHoldRow {
    pub(super) async fn mark_settled(
        database: &afd_db::Db,
        attempt_id: &Uuid7,
        has_usage: bool,
    ) -> crate::Result<()> {
        let mut conn = database.acquire().await?;
        if has_usage {
            sqlx::query(super::sql::MARK_HOLD_SETTLED)
                .bind(attempt_id)
                .execute(&mut *conn)
                .await
                .map_err(crate::error::query(super::CONTEXT_HOLD))?;
        } else {
            let released: Option<Uuid7> = sqlx::query_scalar(super::sql::RELEASE_HOLD_IMMEDIATE)
                .bind(attempt_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(crate::error::query(super::CONTEXT_HOLD))?;
            if released.is_some() {
                af_observability::producers::billing::tranche_replenishment(
                    TrancheTier::Hold,
                    af_observability::metrics::label::billing::TrancheOutcome::Released,
                );
            }
        }
        Ok(())
    }

    /// Reads the tenant wallet's available balance together with the attempt's
    /// active hold and queued spend in one consistent snapshot, returning
    /// effective low-balance headroom without exposing sibling attempts' holds.
    pub(super) async fn resolve_headroom(
        database: &afd_db::Db,
        tenant_id: &Uuid7,
        attempt_id: Option<&Uuid7>,
        available_before: i64,
        uncovered_spend: i64,
    ) -> crate::Result<i64> {
        let Some(attempt_id) = attempt_id else {
            return Ok(available_before.saturating_sub(uncovered_spend));
        };
        let mut conn = database.acquire().await?;
        let hold: Self = sqlx::query_as(super::sql::ATTEMPT_HOLD_HEADROOM)
            .bind(tenant_id)
            .bind(attempt_id)
            .fetch_one(&mut *conn)
            .await
            .map_err(crate::error::query(super::CONTEXT_HOLD))?;
        Ok(hold.effective_balance(uncovered_spend))
    }

    /// Computes effective headroom for a low-balance attempt from a single
    /// snapshot of wallet availability, own hold, and queued spend.
    pub(super) const fn effective_balance(&self, uncovered_spend: i64) -> i64 {
        if self.held_nanos > 0 {
            let pending = if self.has_events {
                self.queued_nanos
            } else {
                uncovered_spend
            };
            self.available_nanos
                .saturating_add(self.held_nanos)
                .saturating_sub(pending)
        } else {
            self.available_nanos.saturating_sub(uncovered_spend)
        }
    }
}

pub(super) fn parse_tier(stored: Option<&str>) -> Option<TrancheTier> {
    match stored {
        Some(value) if value == TrancheTier::High.as_str() => Some(TrancheTier::High),
        Some(value) if value == TrancheTier::Mid.as_str() => Some(TrancheTier::Mid),
        Some(value) if value == TrancheTier::Hold.as_str() => Some(TrancheTier::Hold),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tier_covers_hold_and_unknown_values() {
        assert_eq!(parse_tier(Some("high")), Some(TrancheTier::High));
        assert_eq!(parse_tier(Some("mid")), Some(TrancheTier::Mid));
        assert_eq!(parse_tier(Some("hold")), Some(TrancheTier::Hold));
        assert_eq!(parse_tier(Some("unknown")), None);
        assert_eq!(parse_tier(None), None);
    }
}
