//! The run time one metering pass measured, and where its lines are logged.

use af_core::id::Uuid7;
use afd_billing::biller::Settlement;
use jiff::Timestamp;

use crate::error::Result;

/// The run time one metering pass measured, as its trailing row carries it.
#[derive(Debug)]
pub(crate) struct Slice {
    /// The runtime line's number: milliseconds from the run's start to the
    /// slice's start.
    pub runtime_seq: i64,
    /// Where the measured time ends, which is the runtime line's `at`.
    pub checked_at: Timestamp,
    /// When the run began, which opens the lines' pricing window.
    pub started_at: Timestamp,
    /// Runtime since the run's cursor, in milliseconds.
    pub runtime_ms: i64,
    /// Who pays.
    pub tenant_id: Uuid7,
    /// Where the work ran.
    pub workspace_id: Uuid7,
    /// The fleet the lines name.
    pub fleet_id: Uuid7,
    /// The fleet's name when the lines were written; `None` once purged.
    pub fleet_name: Option<String>,
    /// The event the run answered.
    pub turn_id: Uuid7,
}

/// The slice columns of a metering statement's answer.
///
/// Every column is nullable because the row comes from a `LEFT JOIN` on the
/// fence: a pass that lost it measured nothing.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct SliceColumns {
    checked_at: Option<jiff_sqlx::Timestamp>,
    started_at: Option<jiff_sqlx::Timestamp>,
    d_ms: Option<i64>,
    tenant_id: Option<Uuid7>,
    workspace_id: Option<Uuid7>,
    #[sqlx(default)]
    fleet_id: Option<Uuid7>,
    turn_id: Option<Uuid7>,
    #[sqlx(default)]
    fleet_name: Option<String>,
    runtime_seq: Option<i64>,
    #[sqlx(default)]
    has_durable_task: bool,
}

impl SliceColumns {
    /// The measured slice and whether the locked run owns a durable task.
    pub(crate) fn into_slice_with_task(self) -> Option<(Slice, bool)> {
        let has_durable_task = self.has_durable_task;
        Some((
            Slice {
                runtime_seq: self.runtime_seq?,
                checked_at: self.checked_at?.to_jiff(),
                started_at: self.started_at?.to_jiff(),
                runtime_ms: self.d_ms?,
                tenant_id: self.tenant_id?,
                workspace_id: self.workspace_id?,
                fleet_id: self.fleet_id?,
                fleet_name: self.fleet_name,
                turn_id: self.turn_id?,
            },
            has_durable_task,
        ))
    }
}

/// Logs a measured window's lines inside the pass's own transaction. Only runs
/// owning a durable task (`has_durable_task`) lock and update `fleet.tasks`,
/// keeping `billing.wallets` a leaf lock.
///
/// # Errors
/// As [`afd_billing::ledger::log_lines`].
pub(crate) async fn log_measured(
    connection: &mut sqlx::PgConnection,
    entropy: &af_crypto::entropy::Entropy,
    now: Timestamp,
    settled: &Settlement,
    has_durable_task: bool,
) -> Result<(bool, afd_billing::Nanos)> {
    if has_durable_task {
        // Pre-lock the owning durable task before `log_lines` fires
        // `billing.usage_events_settle()` so `billing.wallets` remains a leaf lock.
        crate::durable_task::usage::lock_for_run(&mut *connection, settled.work.id()).await?;
    }
    let fresh = afd_billing::ledger::log_lines(&mut *connection, entropy, now, settled).await?;
    let outcome = if has_durable_task {
        crate::durable_task::usage::record(connection, settled.work.id(), fresh).await?
    } else {
        true
    };
    Ok((outcome, fresh))
}

/// Logs mid-run model usage lines inside the caller's transaction and returns
/// `(task_running, model_nanos, max_model_seq)` in the same `INSERT` statement.
/// Only runs owning a durable task (`has_durable_task`) pre-lock and update
/// `fleet.tasks`, keeping `billing.wallets` a leaf lock.
///
/// # Errors
/// As [`afd_billing::ledger::log_lines_with_max_seq`].
pub(crate) async fn log_measured_with_max_seq(
    connection: &mut sqlx::PgConnection,
    entropy: &af_crypto::entropy::Entropy,
    now: Timestamp,
    settled: &Settlement,
    has_durable_task: bool,
) -> Result<(bool, afd_billing::Nanos, Option<u32>)> {
    if has_durable_task {
        // Pre-lock the owning durable task before `log_lines_with_max_seq` fires
        // `billing.usage_events_settle()` so `billing.wallets` remains a leaf lock.
        crate::durable_task::usage::lock_for_run(&mut *connection, settled.work.id()).await?;
    }
    let logged =
        afd_billing::ledger::log_lines_with_max_seq(&mut *connection, entropy, now, settled)
            .await?;
    let outcome = if has_durable_task {
        crate::durable_task::usage::record(connection, settled.work.id(), logged.model_nanos)
            .await?
    } else {
        true
    };
    Ok((outcome, logged.model_nanos, logged.max_model_seq))
}
