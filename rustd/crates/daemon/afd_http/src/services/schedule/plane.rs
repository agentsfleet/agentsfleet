//! The plane's answer to every verb the schedules seam declares.
//!
//! Every read and write a route makes names the workspace its caller was
//! proven in, and the fleet is checked against it before any schedule of the
//! fleet is read, claimed or pushed — see `afd_cron`'s `Schedules::holds_fleet`.
//! The run-guarded writes are the exception, because the run already
//! binds the fleet to its workspace; they live in `guarded`.

use af_core::id::Uuid7;
use afd_cron::{
    Change, DesiredStatus, EditRequest, FireTarget, Fired, NewSchedule, NewTimer, Reconciled,
    Refused, Released, Result as CronResult, Schedule, Timer,
};
use afd_db::Precondition;
use jiff::Timestamp;

use super::{FleetSchedules, SchedulePlane};

/// A `once` schedule retired after its fire.
const EVENT_RETIRED: &str = "schedule_once_retired";

/// A `once` schedule's moment came while another syncer held its row.
const EVENT_RETIRE_HELD: &str = "schedule_once_retire_held";

impl FleetSchedules for SchedulePlane {
    async fn edit(&self, request: EditRequest<'_>, now: Timestamp) -> CronResult<Reconciled> {
        let token = self.token(now)?;
        let held = self.store().edit(request, &token).await?;
        self.service.reconcile(&held, &token).await
    }

    async fn list(&self, workspace: &Uuid7, fleet: &Uuid7) -> CronResult<Vec<Schedule>> {
        self.store().list_in_workspace(workspace, fleet).await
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
    ) -> CronResult<Result<Reconciled, Refused>> {
        let token = self.token(now)?;
        match self.store().create(workspace, new, &token, now).await? {
            Err(refused) => Ok(Err(refused)),
            Ok(created) => Ok(Ok(self.service.reconcile(&created, &token).await?)),
        }
    }

    async fn change(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
    ) -> CronResult<Option<Reconciled>> {
        let token = self.token(now)?;
        let Some(held) = self
            .store()
            .claim_change_in_workspace(workspace, fleet, schedule, change, &token)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(self.service.reconcile(&held, &token).await?))
    }

    fn create_guarded(
        &self,
        workspace: &Uuid7,
        schedule: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<Reconciled, Refused>>> + Send {
        self.create_under(workspace, schedule, new, now, guard)
    }

    fn change_guarded(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<Option<Reconciled>, Refused>>> + Send {
        self.change_under(fleet, schedule, change, now, guard)
    }

    async fn sync(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
        now: Timestamp,
        attempts: afd_cron::Attempts,
    ) -> CronResult<Option<Reconciled>> {
        let token = self.token(now)?;
        let Some(held) = self
            .store()
            .claim_current_in_workspace(workspace, fleet, schedule, &token)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(
            self.service.reconcile_with(&held, &token, attempts).await?,
        ))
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
        now: Timestamp,
    ) -> CronResult<Fired> {
        let fired = self.fire.deliver(schedule, target, message_id).await?;
        if target.once {
            self.retire(&target.workspace, &target.fleet, schedule, now)
                .await?;
        }
        Ok(fired)
    }

    async fn release_on(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        fleet: &Uuid7,
        now: Timestamp,
    ) -> CronResult<Released> {
        let deadline = tokio::time::Instant::now() + afd_cron::qstash::CALL_BUDGET;
        self.service
            .release_fleet_on(connection, workspace, fleet, now, deadline)
            .await
    }

    async fn retire(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
        now: Timestamp,
    ) -> CronResult<()> {
        let retiring = Change {
            desired_status: Some(DesiredStatus::Deleting),
            ..Change::default()
        };
        let claimed = self
            .change(workspace, fleet, schedule, retiring, now)
            .await?
            .is_some();
        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let fleet_id = fleet.as_str();
        let schedule_id = schedule.as_str();
        if claimed {
            tracing::info!(fleet_id, schedule_id, event = EVENT_RETIRED);
            return Ok(());
        }
        // Nothing claimed: the row is gone, which is retired, or another
        // syncer holds it, which is not yet. Read through the workspace like
        // every other verb here, so a caller naming a foreign fleet learns
        // nothing from which of the two it was.
        if self.one(workspace, fleet, schedule).await?.is_none() {
            return Ok(());
        }
        let error_code = af_core::error_code::SCHEDULE_SYNCING.as_str();
        tracing::warn!(error_code, fleet_id, schedule_id, event = EVENT_RETIRE_HELD);
        Err(afd_cron::error::retire_held())
    }

    async fn create_timer_guarded(
        &self,
        new: NewTimer<'_>,
        guard: &dyn Precondition,
    ) -> CronResult<Result<Timer, Refused>> {
        self.timers().create_guarded(new, guard).await
    }

    async fn list_timers(&self, fleet: &Uuid7, limit: i64) -> CronResult<Vec<Timer>> {
        self.timers().list_for_fleet(fleet, limit).await
    }

    async fn cancel_timer(&self, fleet: &Uuid7, timer: &Uuid7) -> CronResult<bool> {
        self.timers().cancel_for_fleet(fleet, timer).await
    }
}
