//! A fleet's armed timers, a page at a time.

use af_core::id::Uuid7;
use af_core::paging::{After, Walk, Walked};
use jiff_sqlx::ToSqlx as _;

use super::model::{Timer, TimerRow, TimerType};
use super::sql as queries;
use super::store::TimerStore;
use crate::error::{Result, query};
use crate::store::PAGE_TEXT_BYTES;

const CONTEXT_LIST: &str = "list fleet timers";

#[derive(sqlx::FromRow)]
struct ListedRow {
    #[sqlx(flatten)]
    timer: TimerRow,
    has_next: bool,
}

impl TimerStore {
    /// One page of the active user-visible (`one_shot`, `cron`) timers of
    /// `fleet_id`, the next to fire first.
    ///
    /// # Errors
    /// Propagates datastore or row-decoding failures.
    pub async fn list_for_fleet(&self, fleet_id: &Uuid7, walk: &Walk) -> Result<Walked<Timer>> {
        let mut conn = self.database.acquire().await?;
        let after = walk.after.as_ref();
        let rows: Vec<ListedRow> = sqlx::query_as(queries::LIST_FLEET_TIMERS)
            .bind(fleet_id)
            .bind(TimerType::USER_VISIBLE)
            .bind(after.map(|after| after.at.to_sqlx()))
            .bind(after.map(|after| &after.id))
            .bind(i64::from(walk.limit))
            .bind(PAGE_TEXT_BYTES)
            .fetch_all(&mut *conn)
            .await
            .map_err(query(CONTEXT_LIST))?;
        let more = rows.last().is_some_and(|row| row.has_next);
        let timers = rows
            .into_iter()
            .map(|row| Timer::try_from(row.timer))
            .collect::<Result<Vec<_>>>()?;
        Ok(Walked::new(timers, more, |last| After {
            at: last.fire_at,
            id: last.id.clone(),
        }))
    }
}
