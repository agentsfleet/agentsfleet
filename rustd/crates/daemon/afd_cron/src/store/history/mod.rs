//! Schedule facts share their owning transaction and the existing history path.

mod transaction;

use af_core::id::Uuid7;
use afd_api_wire::activity::{FleetActivity, ScheduleChange, ScheduleSnapshot};
use afd_turns::view::activity::Announcement;
use sqlx::PgConnection;

use crate::{DesiredStatus, Result, Schedule, error};

/// Native schedule mutation facts recorded alongside the write.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Fact {
    Changed(ScheduleChange),
    Removed,
}

/// Display facts proven by one native mutation.
#[derive(Debug)]
pub(crate) struct Receipt<'a> {
    pub(crate) schedule: &'a Schedule,
    pub(crate) fact: Fact,
}

impl Receipt<'_> {
    pub(crate) async fn record_on(
        self,
        connection: &mut PgConnection,
        workspace: &Uuid7,
    ) -> Result<Announcement> {
        afd_turns::view::activity::record_on(
            connection,
            workspace,
            &self.schedule.fleet_id,
            self.payload(),
        )
        .await
        .map_err(error::query(super::CONTEXT_WRITE))
    }

    fn payload(&self) -> FleetActivity<'_> {
        let mut schedule = self.snapshot();
        match self.fact {
            Fact::Changed(change) => FleetActivity::ScheduleChanged { change, schedule },
            Fact::Removed => {
                schedule.status = "removed".into();
                FleetActivity::ScheduleRemoved { schedule }
            }
        }
    }

    fn snapshot(&self) -> ScheduleSnapshot<'_> {
        ScheduleSnapshot {
            schedule_id: self.schedule.schedule_id.as_str().into(),
            description: crate::run::describe(&self.schedule.cron, &self.schedule.timezone).into(),
            message: self.schedule.message.as_str().into(),
            status: self.schedule.desired_status.as_str().into(),
            sync: "synced".into(),
        }
    }
}

impl Fact {
    pub(crate) const fn mutation(status: Option<DesiredStatus>) -> Self {
        Self::Changed(match status {
            Some(DesiredStatus::Paused) => ScheduleChange::Paused,
            Some(DesiredStatus::Active) | None => ScheduleChange::Changed,
        })
    }
}
