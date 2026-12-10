//! The writes a runner's run guards via `afd_db::Precondition`.

use af_core::id::Uuid7;
use afd_db::Precondition;
use jiff::Timestamp;

use super::{Change, NewSchedule, Refused, Schedules};
use crate::error::Result;
use crate::model::Schedule;

impl Schedules {
    /// Creates a schedule under `guard`, keyed by `schedule` for idempotent retry.
    ///
    /// # Errors
    /// Propagates datastore or identifier errors.
    pub async fn create_guarded(
        &self,
        workspace: &Uuid7,
        schedule: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> Result<core::result::Result<Schedule, Refused>> {
        self.insert(workspace, Some(schedule), new, now, Some(guard))
            .await
    }

    /// Updates a schedule under `guard`, resyncing `thread.timers` atomically.
    ///
    /// # Errors
    /// Propagates datastore or identifier errors.
    pub async fn change_guarded(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> Result<core::result::Result<Option<Schedule>, Refused>> {
        self.apply_change(None, fleet, schedule, change, now, Some(guard))
            .await
    }

    /// Deletes a schedule under `guard` (`ON DELETE CASCADE` clears its timers).
    ///
    /// # Errors
    /// Propagates datastore errors.
    pub async fn delete_guarded(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        guard: &dyn Precondition,
    ) -> Result<core::result::Result<bool, Refused>> {
        self.apply_delete(None, fleet, schedule, Some(guard)).await
    }
}
