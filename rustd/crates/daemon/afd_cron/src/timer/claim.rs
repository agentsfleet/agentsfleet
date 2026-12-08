//! Short-transaction `FOR UPDATE SKIP LOCKED` timer claiming and adaptive poll reads.

use std::time::Duration;

use af_core::id::Uuid7;
use afd_db::Db;
use jiff::SignedDuration;
use jiff_sqlx::ToSqlx as _;
use sqlx::{Connection as _, Postgres, Transaction};

use super::jitter::next_cron_fire;
use super::model::{ClaimedTimer, TimerType};
use super::sql as queries;
use crate::error::{Result, query, row_unreadable};
use crate::model::DEFAULT_TIMEZONE;

/// Maximum due timers claimed in one short PostgreSQL transaction.
pub const CLAIM_BATCH_LIMIT: i64 = 64;

const CONTEXT_CLAIM: &str = "claim due timers";
const CONTEXT_NEXT_DUE: &str = "read next due timer";
const CONTEXT_CANCEL_RACE: &str = "mark timer cancelled race";

#[derive(Debug, sqlx::FromRow)]
struct ClaimRow {
    id: Uuid7,
    workspace_id: Option<Uuid7>,
    fleet_id: Option<Uuid7>,
    thread_id: Option<Uuid7>,
    schedule_id: Option<Uuid7>,
    durable_task_id: Option<Uuid7>,
    timer_type: String,
    prompt: String,
    fire_at: jiff_sqlx::Timestamp,
    cron_expression: Option<String>,
    timezone: Option<String>,
    exact_timing: bool,
    max_iterations: Option<i32>,
    fired_count: i32,
    daemon: bool,
    claimed_at: jiff_sqlx::Timestamp,
}

/// Claims up to [`CLAIM_BATCH_LIMIT`] due rows in one short `FOR UPDATE SKIP LOCKED`
/// transaction, advancing recurring/system `fire_at` or stamping `fired_at` before commit.
///
/// # Errors
/// Propagates datastore errors or unreadable rows without partial commits.
pub async fn claim_batch(database: &Db) -> Result<Vec<ClaimedTimer>> {
    let mut conn = database.acquire().await?;
    let mut tx = conn.begin().await.map_err(query(CONTEXT_CLAIM))?;
    let rows: Vec<ClaimRow> = sqlx::query_as(queries::CLAIM_DUE_TIMERS)
        .bind(CLAIM_BATCH_LIMIT)
        .fetch_all(&mut *tx)
        .await
        .map_err(query(CONTEXT_CLAIM))?;
    if rows.is_empty() {
        tx.commit().await.map_err(query(CONTEXT_CLAIM))?;
        return Ok(Vec::new());
    }
    let mut claimed = Vec::with_capacity(rows.len());
    for row in rows {
        claimed.push(advance_row(&mut tx, row).await?);
    }
    tx.commit().await.map_err(query(CONTEXT_CLAIM))?;
    Ok(claimed)
}

async fn advance_row(tx: &mut Transaction<'_, Postgres>, row: ClaimRow) -> Result<ClaimedTimer> {
    let timer_type =
        TimerType::parse(&row.timer_type).ok_or_else(|| row_unreadable("timer_type"))?;
    let prior_count =
        u32::try_from(row.fired_count).map_err(|_range| row_unreadable("fired_count"))?;
    let next_count = prior_count.saturating_add(1);
    let next_count_i32 = i32::try_from(next_count).unwrap_or(i32::MAX);
    let max_iterations = row
        .max_iterations
        .map(|v| u32::try_from(v).map_err(|_range| row_unreadable("max_iterations")))
        .transpose()?;
    let claimed_at = row.claimed_at.to_jiff();

    let exhausted = match timer_type {
        TimerType::OneShot | TimerType::HeadRefreshRetry => {
            stamp_fired(tx, &row.id, next_count_i32).await?;
            false
        }
        TimerType::Cron => {
            advance_cron(
                tx,
                &row,
                next_count,
                next_count_i32,
                max_iterations,
                claimed_at,
            )
            .await?
        }
        periodic => {
            let interval = periodic
                .system_lease_interval()
                .unwrap_or(Duration::from_secs(30));
            let signed =
                SignedDuration::try_from(interval).unwrap_or(SignedDuration::from_secs(30));
            let next_at = claimed_at.checked_add(signed).unwrap_or(claimed_at);
            reschedule(tx, &row.id, next_at, next_count_i32).await?;
            false
        }
    };

    Ok(ClaimedTimer {
        id: row.id,
        workspace_id: row.workspace_id,
        fleet_id: row.fleet_id,
        thread_id: row.thread_id,
        schedule_id: row.schedule_id,
        durable_task_id: row.durable_task_id,
        timer_type,
        prompt: row.prompt,
        fire_at: row.fire_at.to_jiff(),
        claimed_at,
        exact_timing: row.exact_timing,
        max_iterations,
        fired_count: next_count,
        daemon: row.daemon,
        exhausted,
    })
}

async fn advance_cron(
    tx: &mut Transaction<'_, Postgres>,
    row: &ClaimRow,
    next_count: u32,
    next_count_i32: i32,
    max_iterations: Option<u32>,
    claimed_at: jiff::Timestamp,
) -> Result<bool> {
    if max_iterations.is_some_and(|max| next_count >= max) {
        stamp_fired(tx, &row.id, next_count_i32).await?;
        return Ok(true);
    }
    let tz = row.timezone.as_deref().unwrap_or(DEFAULT_TIMEZONE);
    let next_at = row.cron_expression.as_deref().and_then(|cron| {
        next_cron_fire(&row.id, next_count, cron, tz, claimed_at, row.exact_timing)
    });
    if let Some(next_at) = next_at {
        reschedule(tx, &row.id, next_at, next_count_i32).await?;
        Ok(false)
    } else {
        stamp_fired(tx, &row.id, next_count_i32).await?;
        Ok(true)
    }
}

async fn stamp_fired(
    tx: &mut Transaction<'_, Postgres>,
    id: &Uuid7,
    fired_count: i32,
) -> Result<()> {
    sqlx::query(queries::STAMP_FIRED)
        .bind(id)
        .bind(fired_count)
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT_CLAIM))?;
    Ok(())
}

async fn reschedule(
    tx: &mut Transaction<'_, Postgres>,
    id: &Uuid7,
    fire_at: jiff::Timestamp,
    fired_count: i32,
) -> Result<()> {
    sqlx::query(queries::RESCHEDULE_CLAIMED)
        .bind(id)
        .bind(fire_at.to_sqlx())
        .bind(fired_count)
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT_CLAIM))?;
    Ok(())
}

/// Stamps `cancelled_at` after a post-claim race found the owning fleet archived or deleted.
///
/// # Errors
/// Propagates datastore failures.
pub async fn mark_cancelled_race(database: &Db, timer_id: &Uuid7) -> Result<()> {
    let mut conn = database.acquire().await?;
    sqlx::query(queries::MARK_CANCELLED_RACE)
        .bind(timer_id)
        .execute(&mut *conn)
        .await
        .map_err(query(CONTEXT_CANCEL_RACE))?;
    Ok(())
}

/// Reads `MIN(fire_at) - statement_timestamp()` clamped to `[0, max_poll]`.
///
/// # Errors
/// Propagates datastore failures.
pub async fn next_due_delay(database: &Db, max_poll: Duration) -> Result<Duration> {
    let mut conn = database.acquire().await?;
    let delay_secs: Option<f64> = sqlx::query_scalar(queries::NEXT_DUE_DELAY)
        .fetch_one(&mut *conn)
        .await
        .map_err(query(CONTEXT_NEXT_DUE))?;
    let Some(secs) = delay_secs else {
        return Ok(max_poll);
    };
    if secs <= 0.0 || !secs.is_finite() {
        return Ok(Duration::ZERO);
    }
    Ok(Duration::from_secs_f64(secs).min(max_poll))
}
