//! The plane's answer to every verb the schedules seam declares.

use af_core::id::Uuid7;
use af_core::paging::{Walk, Walked};
use afd_cron::{
    Change, EditRequest, FireTarget, Fired, NewSchedule, NewTimer, Refused, Result as CronResult,
    Schedule, Timer,
};
use afd_db::Precondition;
use jiff::Timestamp;

use super::{FleetSchedules, SchedulePlane};

/// A `once` schedule retired after its fire.
const EVENT_RETIRED: &str = "schedule_once_retired";

impl FleetSchedules for SchedulePlane {
    async fn edit(&self, request: EditRequest<'_>, now: Timestamp) -> CronResult<Schedule> {
        self.store().edit(request, now).await
    }

    async fn list(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        walk: &Walk,
    ) -> CronResult<Walked<Schedule>> {
        self.store().list(workspace, fleet, walk).await
    }

    async fn one(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
    ) -> CronResult<Option<Schedule>> {
        self.store()
            .one_in_workspace(workspace, fleet, schedule)
            .await
    }

    async fn create(
        &self,
        workspace: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
    ) -> CronResult<Result<Schedule, Refused>> {
        self.store().create(workspace, new, now).await
    }

    async fn change(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
    ) -> CronResult<Option<Schedule>> {
        self.store()
            .change_in_workspace(workspace, fleet, schedule, change, now)
            .await
    }

    async fn delete(&self, workspace: &Uuid7, fleet: &Uuid7, schedule: &Uuid7) -> CronResult<bool> {
        self.store()
            .delete_in_workspace(workspace, fleet, schedule)
            .await
    }

    fn create_guarded(
        &self,
        workspace: &Uuid7,
        schedule: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<Schedule, Refused>>> + Send {
        self.create_under(workspace, schedule, new, now, guard)
    }

    fn change_guarded(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<Option<Schedule>, Refused>>> + Send {
        self.change_under(fleet, schedule, change, now, guard)
    }

    fn delete_guarded(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<bool, Refused>>> + Send {
        self.delete_under(fleet, schedule, guard)
    }

    fn fire_target(
        &self,
        schedule: &Uuid7,
    ) -> impl Future<Output = CronResult<Option<FireTarget>>> + Send {
        self.store().fire_target(schedule)
    }

    async fn fire(
        &self,
        schedule: &Uuid7,
        target: &FireTarget,
        message_id: &str,
        _now: Timestamp,
    ) -> CronResult<Fired> {
        let fired = self.fire.deliver(schedule, target, message_id).await?;
        if target.once {
            let removed = self
                .store()
                .delete_in_workspace(&target.workspace, &target.fleet, schedule)
                .await?;
            if removed {
                let fleet_id = target.fleet.as_str();
                let schedule_id = schedule.as_str();
                tracing::info!(fleet_id, schedule_id, event = EVENT_RETIRED);
            }
        }
        Ok(fired)
    }

    async fn create_timer_guarded(
        &self,
        new: NewTimer<'_>,
        guard: &dyn Precondition,
    ) -> CronResult<Result<Timer, Refused>> {
        self.timers().create_guarded(new, guard).await
    }

    async fn list_timers(&self, fleet: &Uuid7, walk: &Walk) -> CronResult<Walked<Timer>> {
        self.timers().list_for_fleet(fleet, walk).await
    }

    async fn cancel_timer(&self, fleet: &Uuid7, timer: &Uuid7) -> CronResult<bool> {
        self.timers().cancel_for_fleet(fleet, timer).await
    }

    async fn cancel_timer_guarded(
        &self,
        fleet: &Uuid7,
        timer: &Uuid7,
        guard: &dyn Precondition,
    ) -> CronResult<Result<bool, Refused>> {
        self.timers()
            .cancel_for_fleet_guarded(fleet, timer, guard)
            .await
    }
}
