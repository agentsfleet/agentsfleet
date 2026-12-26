//! Reads share the schedule decoder and never reach the external scheduler.

use super::{CONTEXT_READ, PAGE_TEXT_BYTES, Schedules};
use crate::{Result, Schedule, error, sql};
use af_core::id::Uuid7;
use af_core::paging::{After, Walk, Walked};
use jiff_sqlx::ToSqlx as _;

#[derive(sqlx::FromRow)]
struct ListedRow {
    #[sqlx(flatten)]
    schedule: Schedule,
    has_next: bool,
}

impl Schedules {
    /// One page of this fleet's schedules, oldest first, when `fleet` belongs
    /// to `workspace`, or an empty one otherwise, checked in the same statement
    /// with no extra round trip.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and a row this build cannot
    /// read.
    pub async fn list(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        walk: &Walk,
    ) -> Result<Walked<Schedule>> {
        let mut connection = self.database.acquire().await?;
        let after = walk.after.as_ref();
        let rows: Vec<ListedRow> = sqlx::query_as(sql::LIST_FOR_FLEET)
            .bind(fleet)
            .bind(workspace)
            .bind(after.map(|after| after.at.to_sqlx()))
            .bind(after.map(|after| &after.id))
            .bind(i64::from(walk.limit))
            .bind(PAGE_TEXT_BYTES)
            .fetch_all(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_READ))?;
        let more = rows.last().is_some_and(|row| row.has_next);
        let schedules = rows.into_iter().map(|row| row.schedule).collect();
        Ok(Walked::new(schedules, more, |last: &Schedule| After {
            at: last.created_at,
            id: last.schedule_id.clone(),
        }))
    }

    /// One schedule of this fleet's.
    ///
    /// # Errors
    /// As [`Self::list`].
    pub async fn one(&self, fleet: &Uuid7, schedule: &Uuid7) -> Result<Option<Schedule>> {
        self.one_scoped(fleet, schedule, None).await
    }

    /// One schedule of `fleet`'s when `fleet` belongs to `workspace`, checked
    /// in the same statement with no extra round trip.
    ///
    /// # Errors
    /// As [`Self::list`].
    pub async fn one_in_workspace(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
    ) -> Result<Option<Schedule>> {
        self.one_scoped(fleet, schedule, Some(workspace)).await
    }

    async fn one_scoped(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        workspace: Option<&Uuid7>,
    ) -> Result<Option<Schedule>> {
        let mut connection = self.database.acquire().await?;
        sqlx::query_as::<_, Schedule>(sql::SELECT_ONE)
            .bind(schedule)
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_READ))
    }
}
