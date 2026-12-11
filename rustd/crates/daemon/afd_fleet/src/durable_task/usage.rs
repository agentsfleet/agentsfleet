//! Accounting accepts original measured costs independently of semantic authority.

use crate::{Result, error::query};
use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_billing::Nanos;
use sqlx::PgConnection;

const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// Pre-locks the run's owning `fleet.durable_tasks` row (`FOR UPDATE`) so any
/// transaction that writes `billing.usage_events` (whose trigger locks
/// `billing.wallets` as a leaf) acquires `fleet.durable_tasks` first.
pub(crate) async fn lock_for_run(connection: &mut PgConnection, run: &Uuid7) -> Result<()> {
    sqlx::query_scalar::<_, Uuid7>(
        "SELECT t.id
           FROM exec.attempts l
           JOIN fleet.durable_tasks t
             ON t.id = l.durable_task_id
            AND t.fleet_id = l.fleet_id
            AND t.workspace_id = l.workspace_id
          WHERE l.id = $1 AND l.durable_task_id IS NOT NULL
          FOR UPDATE OF t",
    )
    .bind(run)
    .fetch_optional(connection)
    .await
    .map_err(query("lock durable task before billing usage write"))?;
    Ok(())
}

/// Adds a run's measured model spend and running time to its durable task and
/// answers whether the task still runs. Usage only counts: no total stops a
/// task, and the payer's wallet is the one spend bound (`run/renew`).
pub(crate) async fn record(
    connection: &mut PgConnection,
    run: &Uuid7,
    model_nanos: Nanos,
) -> Result<bool> {
    // Existing metering already owns thread/run. `usage_record.sql` locks the
    // task row first, then reads `clock_timestamp()` after the lock wait.
    sqlx::query_scalar(include_str!("sql/usage_record.sql"))
        .bind(run)
        .bind(model_nanos.as_i64())
        .bind(NANOS_PER_SECOND)
        .bind(DurableTaskState::Running.as_str())
        .fetch_one(&mut *connection)
        .await
        .map_err(query(
            "record original task usage without accepting stale semantics",
        ))
}
