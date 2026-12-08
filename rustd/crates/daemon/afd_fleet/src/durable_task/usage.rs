//! Accounting accepts original measured costs independently of semantic authority.

use crate::{Result, error::query};
use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_billing::Nanos;
use sqlx::PgConnection;

use super::{DurableTaskScope, stop_report::StopReport};

const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// Result of recording measured usage on a durable task run.
#[derive(Debug)]
pub(crate) struct UsageOutcome {
    pub allowed: bool,
    pub exhausted: Option<StopReport>,
}

impl UsageOutcome {
    pub(crate) const fn allowed() -> Self {
        Self {
            allowed: true,
            exhausted: None,
        }
    }
}

#[derive(sqlx::FromRow)]
struct UsageRow {
    allowed: bool,
    exhausted: bool,
    durable_task_id: Option<Uuid7>,
    fleet_id: Option<Uuid7>,
    workspace_id: Option<Uuid7>,
    generation: Option<i64>,
    title: Option<String>,
    reply_provider: Option<String>,
    reply_address: Option<String>,
}

pub(crate) async fn record(
    connection: &mut PgConnection,
    run: &Uuid7,
    model_nanos: Nanos,
) -> Result<UsageOutcome> {
    // Existing metering already owns thread/run. `usage_record.sql` locks the
    // task row first, then reads `clock_timestamp()` after the lock wait.
    let row: UsageRow = sqlx::query_as(include_str!("sql/usage_record.sql"))
        .bind(run)
        .bind(model_nanos.as_i64())
        .bind(NANOS_PER_SECOND)
        .bind(DurableTaskState::Exhausted.as_str())
        .bind(DurableTaskState::Running.as_str())
        .fetch_one(&mut *connection)
        .await
        .map_err(query(
            "record original task usage without accepting stale semantics",
        ))?;
    let exhausted = if row.exhausted
        && let (
            Some(durable_task_id),
            Some(fleet_id),
            Some(workspace_id),
            Some(generation),
            Some(title),
        ) = (
            row.durable_task_id,
            row.fleet_id,
            row.workspace_id,
            row.generation,
            row.title,
        ) {
        afd_cron::TimerStore::cancel_for_task(connection, &durable_task_id).await?;
        Some(StopReport {
            scope: DurableTaskScope {
                workspace_id,
                fleet_id,
            },
            durable_task_id,
            title,
            generation: u64::try_from(generation).unwrap_or(0),
            state: DurableTaskState::Exhausted.as_str(),
            reason: Some("cumulative_limit_reached".to_owned()),
            summary: None,
            reply_provider: row.reply_provider,
            reply_address: row.reply_address,
        })
    } else {
        None
    };
    Ok(UsageOutcome {
        allowed: row.allowed,
        exhausted,
    })
}
