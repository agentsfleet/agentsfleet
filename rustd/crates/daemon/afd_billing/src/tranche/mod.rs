//! Pre-authorized credit tranches and per-attempt low-balance holds backed by
//! `billing.wallets.reserved_nanos`.

mod config;
mod sql;
mod store;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_observability::metrics::label::billing::{TrancheOutcome, TrancheTier};
use af_observability::producers::billing as metrics;
use afd_db::Db;
use jiff::Timestamp;
use parking_lot::Mutex;

use crate::biller::{Account, Ask, Balance, Biller, Funds, ReserveAsk};
use crate::error::{billing_wallet_missing, query};
use crate::{Nanos, Posture, Result};

pub use self::config::{
    DEFAULT_CREDIT_HOLD_SIZE_NANOS, DEFAULT_HOLD_TTL_SECONDS, DEFAULT_SETTLER_INTERVAL,
    DEFAULT_TRANCHE_HIGH_SIZE_NANOS, DEFAULT_TRANCHE_HIGH_THRESHOLD_NANOS,
    DEFAULT_TRANCHE_MID_SIZE_NANOS, DEFAULT_TRANCHE_MID_THRESHOLD_NANOS,
    DEFAULT_TRANCHE_TTL_SECONDS, TrancheConfig,
};

use self::store::{
    HoldRow, LeaseRow, LocalTranche, ReleaseRow, TenantLock, TenantLocks, parse_tier,
};

const CONTEXT_TRANCHE: &str = "credit tranche operation";
const CONTEXT_HOLD: &str = "credit hold operation";

/// Credit-tranche and per-attempt-hold [`Biller`] eliminating per-call wallet locks.
///
/// Accounts at or above `mid_threshold` lease per-replica tranches against
/// `billing.wallets.reserved_nanos` and authorize starts and mid-run usage in memory.
/// Accounts below `mid_threshold` reserve per-attempt `billing.credit_holds` rows so
/// concurrent assigners cannot overdraw low-balance wallets. Fails closed on DB outage.
#[derive(Debug, Clone)]
pub struct TrancheBiller {
    database: Db,
    replica_id: Uuid7,
    config: TrancheConfig,
    entropy: Entropy,
    tranches: Arc<Mutex<HashMap<Uuid7, LocalTranche>>>,
    locks: Arc<TenantLocks>,
    draining: Arc<AtomicBool>,
}

impl TrancheBiller {
    /// Builds a tranche biller for one daemon replica using `config`.
    #[must_use]
    pub fn new(database: Db, replica_id: Uuid7, config: TrancheConfig, entropy: Entropy) -> Self {
        Self {
            database,
            replica_id,
            config,
            entropy,
            tranches: Arc::new(Mutex::new(HashMap::new())),
            locks: Arc::new(Mutex::new(HashMap::new())),
            draining: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns this replica's identifier recorded on leased `billing.credit_tranches` rows.
    #[must_use]
    pub const fn replica_id(&self) -> &Uuid7 {
        &self.replica_id
    }

    /// Returns the configured tranche thresholds and intervals.
    #[must_use]
    pub const fn config(&self) -> TrancheConfig {
        self.config
    }

    /// Number of locally cached active tranches held by this replica.
    #[must_use]
    pub fn active_tranche_count(&self) -> usize {
        self.tranches.lock().len()
    }

    fn tenant_lock(&self, tenant: &Uuid7) -> TenantLock {
        TenantLock::acquire(&self.locks, tenant)
    }

    fn try_consume_local(
        &self,
        tenant: &Uuid7,
        spend: i64,
        need_after: i64,
        now: Timestamp,
    ) -> bool {
        let mut map = self.tranches.lock();
        let Some(local) = map.get_mut(tenant) else {
            return false;
        };
        if !local.is_live(now) {
            return false;
        }
        let needed = spend.saturating_add(need_after);
        if local.remaining() < needed {
            return false;
        }
        local.consumed_nanos = local.consumed_nanos.saturating_add(spend);
        true
    }

    async fn retire_local(&self, tenant: &Uuid7) -> Result<i64> {
        let prior = self.tranches.lock().remove(tenant);
        let Some(local) = prior else {
            return Ok(0);
        };
        let remaining = local.remaining();
        let mut conn = self.database.acquire().await?;
        if local.consumed_nanos > 0 {
            let marked: Option<Uuid7> = sqlx::query_scalar(sql::MARK_TRANCHE_DEPLETED)
                .bind(&local.id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(query(CONTEXT_TRANCHE))?;
            Ok(if marked.is_some() { remaining } else { 0 })
        } else {
            let released: ReleaseRow = sqlx::query_as(sql::RELEASE_TRANCHE)
                .bind(&local.id)
                .bind(0_i64)
                .fetch_one(&mut *conn)
                .await
                .map_err(query(CONTEXT_TRANCHE))?;
            if released.released
                && let Some(tier) = parse_tier(released.tier.as_deref())
            {
                metrics::tranche_replenishment(tier, TrancheOutcome::Released);
            }
            // Unused tranche capacity was returned to the wallet; nothing was absorbed.
            Ok(0)
        }
    }

    async fn lease_tranche(&self, tenant: &Uuid7, now: Timestamp) -> Result<LeaseRow> {
        let mut conn = self.database.acquire().await?;
        if self.draining.load(Ordering::Acquire) {
            let funds = crate::ledger::balance(&mut *conn, tenant).await?;
            return Ok(LeaseRow::unleased(funds.balance.as_i64()));
        }
        let tranche_id = self.entropy.uuid7(now)?;
        let row: LeaseRow = sqlx::query_as(sql::LEASE_TRANCHE)
            .bind(tenant)
            .bind(&tranche_id)
            .bind(&self.replica_id)
            .bind(self.config.high_threshold_nanodollars)
            .bind(self.config.high_size_nanodollars)
            .bind(self.config.mid_threshold_nanodollars)
            .bind(self.config.mid_size_nanodollars)
            .bind(self.config.tranche_ttl)
            .bind(TrancheTier::High.as_str())
            .bind(TrancheTier::Mid.as_str())
            .fetch_one(&mut *conn)
            .await
            .map_err(query(CONTEXT_TRANCHE))?;
        if !row.wallet_found {
            return Err(billing_wallet_missing());
        }
        if row.leased
            && let (Some(tier), Some(expires_at)) =
                (parse_tier(row.tier.as_deref()), row.expires_at)
        {
            metrics::tranche_replenishment(tier, TrancheOutcome::Leased);
            self.tranches.lock().insert(
                tenant.clone(),
                LocalTranche {
                    id: tranche_id,
                    leased_nanos: row.leased_nanos,
                    consumed_nanos: 0,
                    expires_at: expires_at.to_jiff(),
                },
            );
        }
        Ok(row)
    }

    async fn reserve_hold(
        &self,
        tenant: &Uuid7,
        attempt_id: &Uuid7,
        floor: Nanos,
        now: Timestamp,
    ) -> Result<Funds> {
        let hold_id = self.entropy.uuid7(now)?;
        let hold_ttl = Duration::from_secs(u64::from(DEFAULT_HOLD_TTL_SECONDS));
        let mut conn = self.database.acquire().await?;
        let row: HoldRow = sqlx::query_as(sql::RESERVE_HOLD)
            .bind(tenant)
            .bind(&hold_id)
            .bind(attempt_id)
            .bind(floor.as_i64())
            .bind(self.config.credit_hold_size_nanodollars)
            .bind(hold_ttl)
            .fetch_one(&mut *conn)
            .await
            .map_err(query(CONTEXT_HOLD))?;
        if !row.wallet_found {
            return Err(billing_wallet_missing());
        }
        if row.admitted {
            if row.newly_held {
                metrics::tranche_replenishment(TrancheTier::Hold, TrancheOutcome::Leased);
            }
            Ok(Funds::Covered)
        } else {
            metrics::tranche_replenishment(TrancheTier::Hold, TrancheOutcome::Exhausted);
            Ok(Funds::Short {
                available: Nanos::from_i64(row.available_before.max(0)),
                asked: floor,
            })
        }
    }
}

#[async_trait::async_trait]
impl Biller for TrancheBiller {
    async fn check(&self, ask: &Ask) -> Result<Funds> {
        let now = clock::now();
        if self.try_consume_local(&ask.payer.tenant, 0, ask.next.as_i64().max(0), now) {
            return Ok(Funds::Covered);
        }
        let funds = self.balance(&ask.payer).await?;
        Ok(Funds::of(funds.balance, ask.next))
    }

    async fn balance(&self, payer: &Account) -> Result<Balance> {
        let mut conn = self.database.acquire().await?;
        crate::ledger::balance(&mut *conn, &payer.tenant).await
    }

    async fn reserve(&self, ask: &ReserveAsk) -> Result<Funds> {
        if ask.posture == Posture::SelfManaged {
            return Ok(Funds::Covered);
        }
        let floor = ask.floor.as_i64().max(0);
        let now = clock::now();
        if self.try_consume_local(&ask.payer.tenant, floor, 0, now) {
            return Ok(Funds::Covered);
        }
        let guard = self.tenant_lock(&ask.payer.tenant);
        let _locked = guard.lock().await;
        if self.try_consume_local(&ask.payer.tenant, floor, 0, now) {
            return Ok(Funds::Covered);
        }
        self.retire_local(&ask.payer.tenant).await?;
        let leased = self.lease_tranche(&ask.payer.tenant, now).await?;
        if leased.leased {
            if self.try_consume_local(&ask.payer.tenant, floor, 0, now) {
                return Ok(Funds::Covered);
            }
            // Floor exceeded one tranche size; fall back to hold check on remaining balance.
            self.retire_local(&ask.payer.tenant).await?;
        }
        self.reserve_hold(&ask.payer.tenant, ask.work.id(), ask.floor, now)
            .await
    }

    async fn deduct(&self, payer: &Account, spent: Nanos, headroom: Nanos) -> Result<Funds> {
        let charged = spent.as_i64().max(0);
        let head = headroom.as_i64().max(0);
        let now = clock::now();
        if self.try_consume_local(&payer.tenant, charged, head, now) {
            return Ok(Funds::Covered);
        }
        let guard = self.tenant_lock(&payer.tenant);
        let _locked = guard.lock().await;
        if self.try_consume_local(&payer.tenant, charged, head, now) {
            return Ok(Funds::Covered);
        }
        let absorbed = self.retire_local(&payer.tenant).await?;
        let uncovered_spend = charged.saturating_sub(absorbed);
        let leased = self.lease_tranche(&payer.tenant, now).await?;
        if leased.leased {
            if let Some(local) = self.tranches.lock().get_mut(&payer.tenant) {
                local.consumed_nanos = local
                    .consumed_nanos
                    .saturating_add(uncovered_spend)
                    .min(local.leased_nanos);
            }
            return Ok(Funds::Covered);
        }
        let effective = leased.available_before.saturating_sub(uncovered_spend);
        if effective >= head && effective > 0 {
            return Ok(Funds::Covered);
        }
        metrics::tranche_replenishment(TrancheTier::Mid, TrancheOutcome::Exhausted);
        Ok(Funds::Short {
            available: Nanos::from_i64(effective.max(0)),
            asked: headroom,
        })
    }

    async fn mark_attempt_settled(&self, attempt_id: &Uuid7, has_usage: bool) -> Result<()> {
        let mut conn = self.database.acquire().await?;
        if has_usage {
            sqlx::query(sql::MARK_HOLD_SETTLED)
                .bind(attempt_id)
                .execute(&mut *conn)
                .await
                .map_err(query(CONTEXT_HOLD))?;
        } else {
            let released: Option<Uuid7> = sqlx::query_scalar(sql::RELEASE_HOLD_IMMEDIATE)
                .bind(attempt_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(query(CONTEXT_HOLD))?;
            if released.is_some() {
                metrics::tranche_replenishment(TrancheTier::Hold, TrancheOutcome::Released);
            }
        }
        Ok(())
    }

    async fn release_all_tranches(&self) -> Result<u64> {
        self.draining.store(true, Ordering::Release);
        let drained: Vec<LocalTranche> = self.tranches.lock().drain().map(|(_, t)| t).collect();
        let mut released_count = 0_u64;
        let mut conn = self.database.acquire().await?;
        for tranche in drained {
            let row: ReleaseRow = sqlx::query_as(sql::RELEASE_TRANCHE)
                .bind(&tranche.id)
                .bind(tranche.consumed_nanos)
                .fetch_one(&mut *conn)
                .await
                .map_err(query(CONTEXT_TRANCHE))?;
            if row.released {
                released_count += 1;
                if let Some(tier) = parse_tier(row.tier.as_deref()) {
                    metrics::tranche_replenishment(tier, TrancheOutcome::Released);
                }
            }
        }
        Ok(released_count)
    }
}
