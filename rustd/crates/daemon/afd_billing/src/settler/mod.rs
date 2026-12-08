//! Asynchronous batched billing settler draining `billing.usage_settlement_queue`,
//! updating `billing.usage_daily`, `fleet.activity_counters`, and `billing.wallets`,
//! and reclaiming expired credit tranches and settled holds.

use std::sync::Arc;
use std::time::Duration;

use af_core::clock;
use af_observability::metrics::label::billing::{TrancheOutcome, TrancheTier};
use af_observability::producers::billing as metrics;
use afd_db::Db;
use jiff::Timestamp;
use sqlx::PgConnection;
use tokio_util::sync::CancellationToken;

use crate::Result;
use crate::biller::Biller;
use crate::error::query;

/// Default maximum events settled per batched transaction.
pub const DEFAULT_BATCH_LIMIT: i32 = 500;

const CONTEXT_SETTLE: &str = "settle billing usage batch";
const SETTLE_SQL: &str = include_str!("settle_usage_events.sql");
const HAS_PENDING_SQL: &str = include_str!("has_pending_settlement.sql");

/// Summary of one asynchronous settlement commit or pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SettleOutcome {
    /// Number of `billing.usage_events` rows drained from the settlement queue.
    pub settled_events: u64,
    /// Expired or depleted high-tier tranches released back into `reserved_nanos`.
    pub expired_high_tranches: u64,
    /// Expired or depleted mid-tier tranches released back into `reserved_nanos`.
    pub expired_mid_tranches: u64,
    /// Expired or settled per-attempt holds released back into `reserved_nanos`.
    pub released_holds: u64,
    /// Age of the oldest settled event in this batch when non-empty.
    pub lag: Option<Duration>,
}

#[derive(sqlx::FromRow)]
struct SettleRow {
    settled_events: i64,
    oldest_created_at: Option<jiff_sqlx::Timestamp>,
    expired_high_tranches: i64,
    expired_mid_tranches: i64,
    released_holds: i64,
}

/// Runs one settlement batch inside the caller's connection or transaction without
/// recording global metrics (for tests exercising mid-transaction rollback).
///
/// # Errors
/// Propagates database errors from `billing.settle_usage_events`.
pub async fn settle_batch_on(
    connection: &mut PgConnection,
    limit: i32,
    now: Timestamp,
) -> Result<SettleOutcome> {
    let row: SettleRow = sqlx::query_as(SETTLE_SQL)
        .bind(limit)
        .bind(TrancheTier::High.as_str())
        .bind(TrancheTier::Mid.as_str())
        .fetch_one(connection)
        .await
        .map_err(query(CONTEXT_SETTLE))?;
    let settled_events = u64::try_from(row.settled_events.max(0)).unwrap_or(0);
    let expired_high_tranches = u64::try_from(row.expired_high_tranches.max(0)).unwrap_or(0);
    let expired_mid_tranches = u64::try_from(row.expired_mid_tranches.max(0)).unwrap_or(0);
    let released_holds = u64::try_from(row.released_holds.max(0)).unwrap_or(0);
    let lag = row.oldest_created_at.map(|oldest| {
        let millis = now
            .duration_since(oldest.to_jiff())
            .as_millis()
            .clamp(0, i128::from(u64::MAX));
        Duration::from_millis(u64::try_from(millis).unwrap_or(0))
    });
    Ok(SettleOutcome {
        settled_events,
        expired_high_tranches,
        expired_mid_tranches,
        released_holds,
        lag,
    })
}

/// Commits one settlement batch on `database` and emits settler lag and tranche release metrics.
///
/// # Errors
/// Propagates database pool or query errors.
pub async fn settle_batch(database: &Db, limit: i32, now: Timestamp) -> Result<SettleOutcome> {
    let mut conn = database.acquire().await?;
    let outcome = settle_batch_on(&mut conn, limit, now).await?;
    observe(&outcome);
    Ok(outcome)
}

/// Drains `billing.usage_settlement_queue` in batches of [`DEFAULT_BATCH_LIMIT`]
/// until the queue is empty, briefly yielding if another replica holds in-flight
/// `SKIP LOCKED` rows that are about to commit.
///
/// # Errors
/// Propagates database pool or query errors.
pub async fn settle_all(database: &Db, now: Timestamp) -> Result<SettleOutcome> {
    const MAX_CONTENTION_WAITS: u32 = 200;
    let mut total = SettleOutcome::default();
    let limit_u64 = u64::try_from(DEFAULT_BATCH_LIMIT).unwrap_or(500);
    let mut contention_waits = 0_u32;
    loop {
        let step = settle_batch(database, DEFAULT_BATCH_LIMIT, now).await?;
        total.settled_events += step.settled_events;
        total.expired_high_tranches += step.expired_high_tranches;
        total.expired_mid_tranches += step.expired_mid_tranches;
        total.released_holds += step.released_holds;
        if let Some(lag) = step.lag {
            total.lag = Some(total.lag.map_or(lag, |cur| cur.max(lag)));
        }
        if step.settled_events >= limit_u64 {
            contention_waits = 0;
            continue;
        }
        let remaining: bool = sqlx::query_scalar(HAS_PENDING_SQL)
            .fetch_one(&mut *database.acquire().await?)
            .await
            .map_err(query(CONTEXT_SETTLE))?;
        if !remaining || contention_waits >= MAX_CONTENTION_WAITS {
            return Ok(total);
        }
        contention_waits += 1;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Supervised 2-second settlement loop; explicitly releases this replica's unused
/// tranches and drains pending events before exit on cancellation.
pub async fn run_loop(
    database: Db,
    biller: Arc<dyn Biller>,
    interval: Duration,
    stop: CancellationToken,
) {
    let tick_every = interval.max(Duration::from_millis(50));
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            () = tokio::time::sleep(tick_every) => {
                if let Err(error) = settle_all(&database, clock::now()).await {
                    let error_code = error.code().as_str();
                    let reason = error.to_string();
                    tracing::warn!(
                        event = "billing_settler_tick_failed",
                        error_code,
                        reason,
                    );
                }
            }
        }
    }
    if let Err(error) = biller.release_all_tranches().await {
        let error_code = error.code().as_str();
        let reason = error.to_string();
        tracing::warn!(
            event = "billing_tranche_drain_release_failed",
            error_code,
            reason,
        );
    }
    if let Err(error) = settle_all(&database, clock::now()).await {
        let error_code = error.code().as_str();
        let reason = error.to_string();
        tracing::warn!(
            event = "billing_settler_drain_failed",
            error_code,
            reason,
        );
    }
}

fn observe(outcome: &SettleOutcome) {
    if let Some(lag) = outcome.lag {
        metrics::settler_lag(outcome.settled_events, lag);
    }
    metrics::tranche_replenishments(
        TrancheTier::High,
        TrancheOutcome::Released,
        outcome.expired_high_tranches,
    );
    metrics::tranche_replenishments(
        TrancheTier::Mid,
        TrancheOutcome::Released,
        outcome.expired_mid_tranches,
    );
    metrics::tranche_replenishments(
        TrancheTier::Hold,
        TrancheOutcome::Released,
        outcome.released_holds,
    );
}
