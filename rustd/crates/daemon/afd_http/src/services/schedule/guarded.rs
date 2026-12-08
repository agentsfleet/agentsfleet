//! The plane's writes under a runner's run.
//!
//! The guard is proved on the write's own transaction (`afd_cron`'s
//! `store::guarded`), so a superseded run writes zero rows.

use af_core::id::Uuid7;
use afd_cron::{Change, NewSchedule, Refused, Result as CronResult, Schedule};
use afd_db::Precondition;
use jiff::Timestamp;

use super::SchedulePlane;

impl SchedulePlane {
    /// Creates a fleet's schedule under `guard`, keyed idempotently by `schedule`.
    pub(super) async fn create_under(
        &self,
        workspace: &Uuid7,
        schedule: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> CronResult<Result<Schedule, Refused>> {
        self.store()
            .create_guarded(workspace, schedule, new, now, guard)
            .await
    }

    /// Changes a fleet's schedule under `guard`.
    pub(super) async fn change_under(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> CronResult<Result<Option<Schedule>, Refused>> {
        self.store()
            .change_guarded(fleet, schedule, change, now, guard)
            .await
    }

    /// Deletes a fleet's schedule under `guard`.
    pub(super) async fn delete_under(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        guard: &dyn Precondition,
    ) -> CronResult<Result<bool, Refused>> {
        self.store().delete_guarded(fleet, schedule, guard).await
    }
}
