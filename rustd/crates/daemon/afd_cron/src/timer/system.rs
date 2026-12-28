//! Cluster-wide system timer arming on [`TimerStore`].

use af_core::clock;
use af_crypto::entropy::Entropy;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::PgConnection;

use super::model::{CancelCondition, TimerType};
use super::sql as queries;
use super::store::TimerStore;
use crate::error::{Result, query};

const CONTEXT_ENSURE_SYSTEM: &str = "ensure cluster system timer";
const EVENT_SYSTEM_ARM_FAILED: &str = "timer_system_arm_failed";

impl TimerStore {
    /// Ensures a single active cluster-wide system timer (`workspace_id IS NULL`) exists
    /// for `timer_type` on an existing caller connection or transaction without emitting
    /// NATS I/O. Returns `true` when the row was inserted or moved earlier so callers
    /// publish [`Self::publish_wake`] only when dispatchers need to wake or shorten sleep.
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn ensure_system_timer_on(
        conn: &mut PgConnection,
        entropy: &Entropy,
        timer_type: TimerType,
        fire_at: Timestamp,
    ) -> Result<bool> {
        let id = entropy.uuid7(clock::now())?;
        let wake: bool = sqlx::query_scalar(queries::ENSURE_SYSTEM_TIMER)
            .bind(&id)
            .bind(timer_type.as_str())
            .bind(fire_at.to_sqlx())
            .bind(CancelCondition::Never.as_str())
            .fetch_one(conn)
            .await
            .map_err(query(CONTEXT_ENSURE_SYSTEM))?;
        Ok(wake)
    }

    /// Best-effort upsert of a cluster-wide system timer on an existing caller
    /// connection, returning `true` when the caller should publish [`Self::publish_wake`]
    /// after releasing the connection. Failures are logged without failing the caller's
    /// already-committed write.
    pub async fn arm_system_timer_on(
        conn: &mut PgConnection,
        entropy: &Entropy,
        timer_type: TimerType,
        fire_at: Timestamp,
    ) -> bool {
        match Self::ensure_system_timer_on(conn, entropy, timer_type, fire_at).await {
            Ok(wake) => wake,
            Err(error) => {
                log_system_arm_failed(timer_type, &error);
                false
            }
        }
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
        let wake =
            Self::ensure_system_timer_on(&mut conn, &self.entropy, timer_type, fire_at).await?;
        drop(conn);
        if wake {
            self.notify_wake().await;
        }
        Ok(())
    }

    /// Best-effort wrapper around [`Self::ensure_system_timer`] that logs datastore
    /// failures without failing the caller's already-committed write.
    pub async fn arm_system_timer(&self, timer_type: TimerType, fire_at: Timestamp) {
        if let Err(error) = self.ensure_system_timer(timer_type, fire_at).await {
            log_system_arm_failed(timer_type, &error);
        }
    }
}

fn log_system_arm_failed(timer_type: TimerType, error: &crate::Error) {
    let af_core::error_code::Logged { error_code, reason } =
        af_core::error_code::Coded::logged(error);
    let timer_type = timer_type.as_str();
    let event = EVENT_SYSTEM_ARM_FAILED;
    tracing::warn!(event, timer_type, error_code, reason);
}
