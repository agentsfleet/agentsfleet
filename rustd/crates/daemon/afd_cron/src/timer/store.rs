//! Durable CRUD operations over `loops.timers` with best-effort NATS wake hints.

use af_core::clock;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_bus::{Handle, Subject};
use afd_db::{Db, Precondition};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::{Connection as _, PgConnection};

use super::model::{CancelCondition, NewTimer, Timer, TimerRow, TimerType};
use super::sql as queries;
use crate::error::{Result, query};
use crate::store::Refused;

const CONTEXT_INSERT: &str = "insert timer";
const CONTEXT_LIST: &str = "list fleet timers";
const CONTEXT_CANCEL: &str = "cancel fleet timer";
const CONTEXT_CANCEL_SCHEDULE: &str = "cancel schedule timers";
const CONTEXT_CANCEL_TASK: &str = "cancel task-scoped timers";
const CONTEXT_ENSURE_SYSTEM: &str = "ensure cluster system timer";
const EVENT_WAKE_FAILED: &str = "timer_wake_publish_failed";
const EVENT_SYSTEM_ARM_FAILED: &str = "timer_system_arm_failed";

/// Store for creating, listing, and cancelling PostgreSQL timers.
#[derive(Debug, Clone)]
pub struct TimerStore {
    database: Db,
    bus: Handle,
    entropy: Entropy,
}

impl TimerStore {
    /// Binds the timer store to a database pool, NATS handle, and entropy source.
    #[must_use]
    pub const fn new(database: Db, bus: Handle, entropy: Entropy) -> Self {
        Self {
            database,
            bus,
            entropy,
        }
    }

    /// The underlying database pool.
    #[must_use]
    pub const fn database(&self) -> &Db {
        &self.database
    }

    /// Inserts a timer row and emits a best-effort `af.timers.wake` hint post-commit.
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn create(&self, input: NewTimer<'_>) -> Result<Timer> {
        let mut conn = self.database.acquire().await?;
        let timer = self.create_on(&mut conn, input).await?;
        drop(conn);
        self.notify_wake().await;
        Ok(timer)
    }

    /// Inserts a timer row only if `guard` holds on the same PostgreSQL transaction,
    /// returning `Ok(Err(Refused::Unheld))` with zero rows written when superseded.
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn create_guarded(
        &self,
        input: NewTimer<'_>,
        guard: &dyn Precondition,
    ) -> Result<core::result::Result<Timer, Refused>> {
        let mut conn = self.database.acquire().await?;
        let mut tx = conn.begin().await.map_err(query(CONTEXT_INSERT))?;
        if input.fleet_id.is_some() || input.thread_id.is_some() {
            sqlx::query(queries::LOCK_GUARD_SCOPE)
                .bind(input.fleet_id)
                .bind(input.thread_id)
                .execute(&mut *tx)
                .await
                .map_err(query(CONTEXT_INSERT))?;
        }
        if !guard.holds(&mut tx).await.map_err(query(CONTEXT_INSERT))? {
            return Ok(Err(Refused::Unheld));
        }
        let timer = self.create_on(&mut tx, input).await?;
        tx.commit().await.map_err(query(CONTEXT_INSERT))?;
        drop(conn);
        self.notify_wake().await;
        Ok(Ok(timer))
    }

    /// Inserts a timer row on an existing caller transaction without emitting NATS I/O.
    /// Callers must call [`Self::notify_wake`] after their transaction commits.
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn create_on(&self, conn: &mut PgConnection, input: NewTimer<'_>) -> Result<Timer> {
        Self::insert_on(conn, &self.entropy, input).await
    }

    /// Inserts a timer row directly on a caller transaction using `entropy` (no bus handle needed).
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn insert_on(
        conn: &mut PgConnection,
        entropy: &Entropy,
        input: NewTimer<'_>,
    ) -> Result<Timer> {
        let minted = match input.id {
            Some(id) => id.clone(),
            None => entropy.uuid7(clock::now())?,
        };
        let max_iterations = input
            .max_iterations
            .map(|v| i32::try_from(v).unwrap_or(i32::MAX));
        let row: TimerRow = sqlx::query_as(queries::INSERT_TIMER)
            .bind(&minted)
            .bind(input.workspace_id)
            .bind(input.fleet_id)
            .bind(input.thread_id)
            .bind(input.schedule_id)
            .bind(input.durable_task_id)
            .bind(input.timer_type.as_str())
            .bind(input.prompt)
            .bind(input.fire_at.to_sqlx())
            .bind(input.cancel_condition.as_str())
            .bind(input.cancel_sender_id)
            .bind(input.cron_expression)
            .bind(input.timezone)
            .bind(input.exact_timing)
            .bind(max_iterations)
            .bind(input.daemon)
            .bind(input.created_by_run_id)
            .fetch_one(conn)
            .await
            .map_err(query(CONTEXT_INSERT))?;
        Timer::try_from(row)
    }

    /// Lists active user-visible (`one_shot`, `cron`) timers for `fleet_id`.
    ///
    /// # Errors
    /// Propagates datastore or row-decoding failures.
    pub async fn list_for_fleet(&self, fleet_id: &Uuid7, limit: i64) -> Result<Vec<Timer>> {
        let mut conn = self.database.acquire().await?;
        let rows: Vec<TimerRow> = sqlx::query_as(queries::LIST_FLEET_TIMERS)
            .bind(fleet_id)
            .bind(TimerType::USER_VISIBLE)
            .bind(limit.clamp(1, 100))
            .fetch_all(&mut *conn)
            .await
            .map_err(query(CONTEXT_LIST))?;
        rows.into_iter().map(Timer::try_from).collect()
    }

    /// Cancels an active user-visible timer owned by `fleet_id`.
    /// Returns `true` if the row was active and cancelled, `false` if absent or already settled.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn cancel_for_fleet(&self, fleet_id: &Uuid7, timer_id: &Uuid7) -> Result<bool> {
        let mut conn = self.database.acquire().await?;
        let cancelled: Option<Uuid7> = sqlx::query_scalar(queries::CANCEL_FLEET_TIMER)
            .bind(timer_id)
            .bind(fleet_id)
            .bind(TimerType::USER_VISIBLE)
            .fetch_optional(&mut *conn)
            .await
            .map_err(query(CONTEXT_CANCEL))?;
        Ok(cancelled.is_some())
    }

    /// Cancels an active user-visible timer owned by `fleet_id` only if `guard`
    /// holds on the same transaction, returning `Ok(Err(Refused::Unheld))` when superseded.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn cancel_for_fleet_guarded(
        &self,
        fleet_id: &Uuid7,
        timer_id: &Uuid7,
        guard: &dyn Precondition,
    ) -> Result<core::result::Result<bool, Refused>> {
        let mut conn = self.database.acquire().await?;
        let mut tx = conn.begin().await.map_err(query(CONTEXT_CANCEL))?;
        sqlx::query(queries::LOCK_GUARD_SCOPE)
            .bind(Some(fleet_id))
            .bind(Option::<&Uuid7>::None)
            .execute(&mut *tx)
            .await
            .map_err(query(CONTEXT_CANCEL))?;
        if !guard.holds(&mut tx).await.map_err(query(CONTEXT_CANCEL))? {
            return Ok(Err(Refused::Unheld));
        }
        let cancelled: Option<Uuid7> = sqlx::query_scalar(queries::CANCEL_FLEET_TIMER)
            .bind(timer_id)
            .bind(fleet_id)
            .bind(TimerType::USER_VISIBLE)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query(CONTEXT_CANCEL))?;
        tx.commit().await.map_err(query(CONTEXT_CANCEL))?;
        Ok(Ok(cancelled.is_some()))
    }

    /// Cancels an active user-visible bare timer (`schedule_id IS NULL`) on the
    /// caller's transaction. Returns `true` when a row was cancelled.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn cancel_bare_on(
        conn: &mut PgConnection,
        fleet_id: &Uuid7,
        timer_id: &Uuid7,
    ) -> Result<bool> {
        let cancelled: Option<Uuid7> = sqlx::query_scalar(queries::CANCEL_BARE_FLEET_TIMER)
            .bind(timer_id)
            .bind(fleet_id)
            .bind(TimerType::USER_VISIBLE)
            .fetch_optional(conn)
            .await
            .map_err(query(CONTEXT_CANCEL))?;
        Ok(cancelled.is_some())
    }

    /// Cancels all active timers linked to `schedule_id` on the caller's transaction.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn cancel_for_schedule(conn: &mut PgConnection, schedule_id: &Uuid7) -> Result<u64> {
        let done = sqlx::query(queries::CANCEL_SCHEDULE_TIMERS)
            .bind(schedule_id)
            .execute(conn)
            .await
            .map_err(query(CONTEXT_CANCEL_SCHEDULE))?;
        Ok(done.rows_affected())
    }

    /// Cancels all active non-daemon (`daemon = false`) timers owned by `durable_task_id`
    /// on the caller's transaction.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn cancel_for_task(conn: &mut PgConnection, durable_task_id: &Uuid7) -> Result<u64> {
        let done = sqlx::query(queries::CANCEL_TASK_TIMERS)
            .bind(durable_task_id)
            .execute(conn)
            .await
            .map_err(query(CONTEXT_CANCEL_TASK))?;
        Ok(done.rows_affected())
    }

    /// Cancels active timers of `timer_type` owned by `durable_task_id` on the caller's transaction.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn cancel_for_task_by_type(
        conn: &mut PgConnection,
        durable_task_id: &Uuid7,
        timer_type: TimerType,
    ) -> Result<u64> {
        let done = sqlx::query(queries::CANCEL_TASK_TIMERS_BY_TYPE)
            .bind(durable_task_id)
            .bind(timer_type.as_str())
            .execute(conn)
            .await
            .map_err(query(CONTEXT_CANCEL_TASK))?;
        Ok(done.rows_affected())
    }

    /// Returns `(total, active)` counts of timers matching `(durable_task_id, timer_type, prompt)`.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn count_for_task_prompt(
        conn: &mut PgConnection,
        durable_task_id: &Uuid7,
        timer_type: TimerType,
        prompt: &str,
    ) -> Result<(u32, u32)> {
        let (total, active): (i64, i64) = sqlx::query_as(queries::COUNT_TASK_TIMERS_BY_TYPE_PROMPT)
            .bind(durable_task_id)
            .bind(timer_type.as_str())
            .bind(prompt)
            .fetch_one(conn)
            .await
            .map_err(query(CONTEXT_LIST))?;
        Ok((
            u32::try_from(total).unwrap_or(u32::MAX),
            u32::try_from(active).unwrap_or(u32::MAX),
        ))
    }

    /// Cancels a single active timer by id on the caller's connection.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn cancel_by_id(conn: &mut PgConnection, timer_id: &Uuid7) -> Result<bool> {
        let cancelled: Option<Uuid7> = sqlx::query_scalar(queries::CANCEL_TIMER_BY_ID)
            .bind(timer_id)
            .fetch_optional(conn)
            .await
            .map_err(query(CONTEXT_CANCEL))?;
        Ok(cancelled.is_some())
    }

    /// Ensures a single active cluster-wide system timer (`workspace_id IS NULL`) exists
    /// for `timer_type` on an existing caller connection or transaction without emitting
    /// NATS I/O. Callers should call [`Self::publish_wake`] after their transaction commits.
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn ensure_system_timer_on(
        conn: &mut PgConnection,
        entropy: &Entropy,
        timer_type: TimerType,
        fire_at: Timestamp,
    ) -> Result<()> {
        let id = entropy.uuid7(clock::now())?;
        sqlx::query(queries::ENSURE_SYSTEM_TIMER)
            .bind(&id)
            .bind(timer_type.as_str())
            .bind(fire_at.to_sqlx())
            .bind(CancelCondition::Never.as_str())
            .execute(conn)
            .await
            .map_err(query(CONTEXT_ENSURE_SYSTEM))?;
        Ok(())
    }

    /// Ensures a single active cluster-wide system timer (`workspace_id IS NULL`) exists
    /// for `timer_type`, deduplicated via `uq_timers_cluster_system_active`.
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn ensure_system_timer(
        &self,
        timer_type: TimerType,
        fire_at: Timestamp,
    ) -> Result<()> {
        let mut conn = self.database.acquire().await?;
        Self::ensure_system_timer_on(&mut conn, &self.entropy, timer_type, fire_at).await?;
        drop(conn);
        self.notify_wake().await;
        Ok(())
    }

    /// Best-effort wrapper around [`Self::ensure_system_timer`] that logs datastore
    /// failures without failing the caller's already-committed write.
    pub async fn arm_system_timer(&self, timer_type: TimerType, fire_at: Timestamp) {
        if let Err(error) = self.ensure_system_timer(timer_type, fire_at).await {
            let af_core::error_code::Logged { error_code, reason } =
                af_core::error_code::Coded::logged(&error);
            let timer_type = timer_type.as_str();
            let event = EVENT_SYSTEM_ARM_FAILED;
            tracing::warn!(event, timer_type, error_code, reason);
        }
    }

    /// Emits a best-effort `af.timers.wake` hint on `bus`; failures are logged and never fail the write.
    pub async fn publish_wake(bus: &Handle) {
        if let Err(failure) = bus.publish(&Subject::TimersWake, "").await {
            let error_code = failure.code().as_str();
            let reason = failure.reason();
            let event = EVENT_WAKE_FAILED;
            tracing::warn!(error_code, reason, event);
        }
    }

    /// Emits a best-effort `af.timers.wake` hint; failures are logged and never fail the write.
    pub async fn notify_wake(&self) {
        Self::publish_wake(&self.bus).await;
    }
}
