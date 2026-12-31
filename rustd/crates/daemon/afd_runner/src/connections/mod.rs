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
use jiff_sqlx::ToSqlx as _;

use crate::capacity::authority::Confirmed;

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
    use af_core::id::Uuid7;
    use jiff::Timestamp;
    use jiff_sqlx::ToSqlx as _;

    use crate::{Result, error::query, store::Runners};

    const SET_HEARTBEAT_EXPIRY: &str = include_str!("set_heartbeat_expiry.sql");
    const CONTEXT_SET_EXPIRY: &str = "set host connection expiry for test";

    /// Expired host cleanup.
    pub const REAP_EXPIRED: &str = super::REAP_EXPIRED;
    /// Restart cleanup.
    pub const REAP_SUPERSEDED: &str = super::REAP_SUPERSEDED;
    /// Milliseconds per second in the runtime meter.
    pub const MS_PER_SEC: i64 = super::MS_PER_SEC;

    /// Moves one host connection's `heartbeat_expires_at` to `expires_at` so integration
    /// tests can drive expired-connection reaping deterministically.
    ///
    /// # Errors
    /// Propagates database failures.
    pub async fn set_heartbeat_expiry(
        runners: &Runners,
        connection_id: &Uuid7,
        expires_at: Timestamp,
    ) -> Result<()> {
        let mut connection = runners.pool().acquire().await?;
        sqlx::query(SET_HEARTBEAT_EXPIRY)
            .bind(connection_id)
            .bind(expires_at.to_sqlx())
            .execute(&mut *connection)
            .await
            .map_err(query(CONTEXT_SET_EXPIRY))?;
        Ok(())
    }
}

/// Earliest pending expiry alongside the Postgres clock instant observed by the same read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpirySnapshot {
    /// Earliest expiry timestamp across eligible rows, or `None` when none exist.
    pub earliest: Option<Timestamp>,
    /// Postgres `statement_timestamp()` at the instant `earliest` was computed.
    pub checked_at: Timestamp,
}

impl ExpirySnapshot {
    /// Returns whether at least one row was already due at `checked_at` (`earliest <= checked_at`).
    #[must_use]
    pub fn is_due(self) -> bool {
        self.earliest.is_some_and(|at| at <= self.checked_at)
    }
}

#[derive(sqlx::FromRow)]
struct ExpiryRow {
    earliest: Option<jiff_sqlx::Timestamp>,
    checked_at: jiff_sqlx::Timestamp,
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
            .bind(af_core::lane::status::ASSIGNING)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_REAP_EXPIRED))?;
        drop(connection);
        Ok(observe_reap(rows, Some(ConnectionReapOutcome::Expired)))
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
        let rows = self
            .opening_rows(superseded_connections, run_nanos_per_sec, None)
            .await?;
        Ok(observe_reap(rows, Some(ConnectionReapOutcome::Superseded)))
    }

    /// Reconcile the complete registration snapshot received on the control
    /// stream before the new session can receive assignments. A missing
    /// attempt expires at confirmation and its original turn remains queued.
    /// A newer heartbeat invalidates the snapshot. Return `None` so the
    /// gateway asks the host to reconnect with its latest registrations.
    ///
    /// # Errors
    /// Reports a database failure before issuing any work on the session.
    pub async fn reconcile_opening(
        &self,
        confirmed: &Confirmed,
        running: &[Uuid7],
        run_nanos_per_sec: i64,
    ) -> Result<Option<ConnectionReapSummary>> {
        if !confirmed.reused {
            return self
                .reap_superseded_connections(&confirmed.superseded_connections, run_nanos_per_sec)
                .await
                .map(Some);
        }
        let rows = self
            .opening_rows(
                std::slice::from_ref(confirmed.authority.connection()),
                run_nanos_per_sec,
                Some((confirmed, running)),
            )
            .await?;
        // Even with no lost work, the owner contributes one row.
        Ok((!rows.is_empty()).then(|| observe_reap(rows, None)))
    }

    async fn opening_rows(
        &self,
        superseded_connections: &[Uuid7],
        run_nanos_per_sec: i64,
        resume: Option<(&Confirmed, &[Uuid7])>,
    ) -> Result<Vec<ReapRow>> {
        if superseded_connections.is_empty() {
            return Ok(Vec::new());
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
            .bind(resume.map(|(_, running)| running))
            .bind(resume.map(|(owner, _)| owner.heartbeat_expires_at.to_sqlx()))
            .bind(resume.map(|(owner, _)| owner.authority.runner()))
            .bind(resume.map(|(owner, _)| owner.authority.initial_revision()))
            .bind(af_core::lane::status::ASSIGNING)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_REAP_SUPERSEDED))?;
        drop(connection);
        Ok(rows)
    }

    /// Earliest `heartbeat_expires_at` across open host connections alongside the
    /// database clock at read time.
    ///
    /// # Errors
    /// Propagates database failures.
    pub async fn next_connection_expiry(&self) -> Result<ExpirySnapshot> {
        let mut connection = self.pool().acquire().await?;
        let row: ExpiryRow = sqlx::query_as(NEXT_EXPIRY)
            .fetch_one(&mut *connection)
            .await
            .map_err(query(CONTEXT_NEXT_EXPIRY))?;
        Ok(ExpirySnapshot {
            earliest: row.earliest.map(jiff_sqlx::Timestamp::to_jiff),
            checked_at: row.checked_at.to_jiff(),
        })
    }
}

fn observe_reap(
    rows: Vec<ReapRow>,
    outcome: Option<ConnectionReapOutcome>,
) -> ConnectionReapSummary {
    let mut attempts_by_conn: BTreeMap<Uuid7, usize> = BTreeMap::new();
    let mut fleets: BTreeSet<Uuid7> = BTreeSet::new();
    let mut attempts_reaped: usize = 0;

    for row in rows {
        if outcome.is_some() {
            *attempts_by_conn.entry(row.conn_id).or_insert(0) += usize::from(row.run_id.is_some());
        }
        if row.run_id.is_some() {
            attempts_reaped += 1;
            runner::runs(row.runner_id.as_str(), RunnerRun::Expired, 1);
        }
        if let Some(fleet_id) = row.fleet_id {
            fleets.insert(fleet_id);
        }
    }

    if let Some(outcome) = outcome {
        for &count in attempts_by_conn.values() {
            fleet::connection_reaped(outcome, count);
        }
    }

    ConnectionReapSummary {
        connections_reaped: attempts_by_conn.len(),
        attempts_reaped,
        fleets: fleets.into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use af_core::clock;

    use super::ExpirySnapshot;

    #[test]
    fn expiry_snapshot_is_due_uses_inclusive_clock_boundary() {
        let checked_at = clock::now();
        let past = clock::before(checked_at, Duration::from_secs(1));
        let future = clock::after(checked_at, Duration::from_secs(1));

        assert!(
            !ExpirySnapshot {
                earliest: None,
                checked_at,
            }
            .is_due()
        );
        assert!(
            ExpirySnapshot {
                earliest: Some(past),
                checked_at,
            }
            .is_due()
        );
        assert!(
            ExpirySnapshot {
                earliest: Some(checked_at),
                checked_at,
            }
            .is_due()
        );
        assert!(
            !ExpirySnapshot {
                earliest: Some(future),
                checked_at,
            }
            .is_due()
        );
    }
}
