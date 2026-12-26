//! One task timer that fires again and again in its own row.

use af_core::id::Uuid7;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::PgConnection;

use super::model::{Timer, TimerRow, TimerType};
use super::sql as queries;
use super::store::TimerStore;
use crate::error::{Result, query};

const CONTEXT_FIND: &str = "find task timer";
const CONTEXT_REARM: &str = "arm a fired timer again";

impl TimerStore {
    /// The newest timer of `(durable_task_id, timer_type, prompt)`, armed or fired;
    /// `None` when there is none or it was cancelled.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn find_for_task_prompt(
        conn: &mut PgConnection,
        durable_task_id: &Uuid7,
        timer_type: TimerType,
        prompt: &str,
    ) -> Result<Option<Timer>> {
        let row: Option<TimerRow> = sqlx::query_as(queries::FIND_TASK_TIMER)
            .bind(durable_task_id)
            .bind(timer_type.as_str())
            .bind(prompt)
            .fetch_optional(conn)
            .await
            .map_err(query(CONTEXT_FIND))?;
        row.map(Timer::try_from).transpose()
    }

    /// Arms the fired timer `timer_id` again for `fire_at`, in its own row and with its
    /// count of fires, on the caller's transaction.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn rearm_on(
        conn: &mut PgConnection,
        timer_id: &Uuid7,
        fire_at: Timestamp,
    ) -> Result<()> {
        sqlx::query(queries::REARM_TIMER)
            .bind(timer_id)
            .bind(fire_at.to_sqlx())
            .execute(conn)
            .await
            .map_err(query(CONTEXT_REARM))?;
        Ok(())
    }
}
