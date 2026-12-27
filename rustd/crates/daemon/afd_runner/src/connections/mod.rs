//! host-connection heartbeat reaping: bulk-expiring attempts on lapsed or superseded
//! `runner.connections` rows in one transaction with runtime billing and wake emission.

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use af_observability::{
    metrics::label::fleet::{ConnectionReapOutcome, RunnerRun},
    producers::fleet::{self, runner},
};
use afd_state::sql::{RUN_STATUS_ACTIVE, RUN_STATUS_EXPIRED};
use jiff::Timestamp;

use crate::{Result, error::query, store::Runners};

const CONTEXT_REAP_EXPIRED: &str = "reap expired host connections";
const CONTEXT_REAP_SUPERSEDED: &str = "reap superseded host connections";
const CONTEXT_NEXT_EXPIRY: &str = "read next host connection expiry";
const MS_PER_SEC: i64 = 1_000;

const REAP_EXPIRED: &str = include_str!("reap_expired.sql");
const REAP_SUPERSEDED: &str = include_str!("reap_superseded.sql");
const NEXT_EXPIRY: &str = include_str!("next_expiry.sql");

/// The plan tests prepare the same statements with the same units as the daemon.
#[cfg(feature = "test-util")]
pub mod test_util {
    /// Expired host cleanup.
    pub const REAP_EXPIRED: &str = super::REAP_EXPIRED;
    /// Restart cleanup.
    pub const REAP_SUPERSEDED: &str = super::REAP_SUPERSEDED;
    /// Milliseconds per second in the runtime meter.
    pub const MS_PER_SEC: i64 = super::MS_PER_SEC;
}

/// Outcome of one bulk host-connection reap pass.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ConnectionReapSummary {
    /// Number of `runner.connections` rows closed and reaped.
    pub connections_reaped: usize,
    /// Total active attempts transitioned to expired with `billed_at` stamped.
    pub attempts_reaped: usize,
    /// Distinct fleets whose threads became reassignable and must be woken.
    pub fleets: Vec<Uuid7>,
}

#[derive(sqlx::FromRow)]
#[expect(
    clippy::struct_field_names,
    reason = "sqlx FromRow mirrors SQL column names in reap_expired.sql"
)]
struct ReapRow {
    conn_id: Uuid7,
    runner_id: Uuid7,
    run_id: Option<Uuid7>,
    fleet_id: Option<Uuid7>,
}

impl Runners {
    /// Bulk-reaps up to 64 expired open host connections and all active attempts bound
    /// to them in one statement, stamping `billed_at`, releasing threads, and recording
    /// `agentsfleet_connection_reaps_total`.
    ///
    /// # Errors
    /// Propagates database failures.
    pub async fn reap_expired_connections(
        &self,
        run_nanos_per_sec: i64,
    ) -> Result<ConnectionReapSummary> {
        let mut connection = self.pool().acquire().await?;
        let rows: Vec<ReapRow> = sqlx::query_as(REAP_EXPIRED)
            .bind(RUN_STATUS_ACTIVE)
            .bind(RUN_STATUS_EXPIRED)
            .bind(MS_PER_SEC)
            .bind(run_nanos_per_sec)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(af_core::lane::status::IDLE)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_REAP_EXPIRED))?;
        drop(connection);
        Ok(observe_reap(rows, ConnectionReapOutcome::Expired))
    }

    /// Bulk-reaps active attempts owned by `superseded_connections` immediately after a
    /// clean runner restart closes prior host connections.
    ///
    /// # Errors
    /// Propagates database failures.
    pub async fn reap_superseded_connections(
        &self,
        superseded_connections: &[Uuid7],
        run_nanos_per_sec: i64,
    ) -> Result<ConnectionReapSummary> {
        if superseded_connections.is_empty() {
            return Ok(ConnectionReapSummary::default());
        }
        let mut connection = self.pool().acquire().await?;
        let rows: Vec<ReapRow> = sqlx::query_as(REAP_SUPERSEDED)
            .bind(RUN_STATUS_ACTIVE)
            .bind(RUN_STATUS_EXPIRED)
            .bind(MS_PER_SEC)
            .bind(run_nanos_per_sec)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(superseded_connections)
            .bind(af_core::lane::status::IDLE)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_REAP_SUPERSEDED))?;
        drop(connection);
        Ok(observe_reap(rows, ConnectionReapOutcome::Superseded))
    }

    /// Earliest `heartbeat_expires_at` across open host connections, if any exist.
    ///
    /// # Errors
    /// Propagates database failures.
    pub async fn next_connection_expiry(&self) -> Result<Option<Timestamp>> {
        let expiry: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(NEXT_EXPIRY)
            .fetch_one(&mut *self.pool().acquire().await?)
            .await
            .map_err(query(CONTEXT_NEXT_EXPIRY))?;
        Ok(expiry.map(jiff_sqlx::Timestamp::to_jiff))
    }
}

fn observe_reap(rows: Vec<ReapRow>, outcome: ConnectionReapOutcome) -> ConnectionReapSummary {
    let mut attempts_by_conn: BTreeMap<Uuid7, usize> = BTreeMap::new();
    let mut fleets: BTreeSet<Uuid7> = BTreeSet::new();
    let mut attempts_reaped: usize = 0;

    for row in rows {
        let count = attempts_by_conn.entry(row.conn_id).or_insert(0);
        if row.run_id.is_some() {
            *count += 1;
            attempts_reaped += 1;
            runner::runs(row.runner_id.as_str(), RunnerRun::Expired, 1);
        }
        if let Some(fleet_id) = row.fleet_id {
            fleets.insert(fleet_id);
        }
    }

    for &count in attempts_by_conn.values() {
        fleet::connection_reaped(outcome, count);
    }

    ConnectionReapSummary {
        connections_reaped: attempts_by_conn.len(),
        attempts_reaped,
        fleets: fleets.into_iter().collect(),
    }
}
