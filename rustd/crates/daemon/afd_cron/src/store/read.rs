//! Reads share the schedule decoder and never reach the external scheduler.

use super::{CONTEXT_READ, Schedules};
use crate::{Result, Schedule, error, sql};
use af_core::id::Uuid7;

impl Schedules {
    /// This fleet's schedules, oldest first.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and a row this build cannot
    /// read.
    pub async fn list(&self, fleet: &Uuid7) -> Result<Vec<Schedule>> {
        self.list_scoped(fleet, None).await
    }

    /// This fleet's schedules when `fleet` belongs to `workspace`, or an empty
    /// list otherwise — checked in the same statement with no extra round trip.
    ///
    /// # Errors
    /// As [`Self::list`].
    pub async fn list_in_workspace(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> Result<Vec<Schedule>> {
        self.list_scoped(fleet, Some(workspace)).await
    }

    async fn list_scoped(&self, fleet: &Uuid7, workspace: Option<&Uuid7>) -> Result<Vec<Schedule>> {
        let mut connection = self.database.acquire().await?;
        sqlx::query_as::<_, Schedule>(sql::LIST_FOR_FLEET)
            .bind(fleet)
            .bind(workspace)
            .fetch_all(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_READ))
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
