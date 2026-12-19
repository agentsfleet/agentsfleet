//! Atomic schedule creation: locks fleet writer turn, enforces caps, writes
//! `fleet.schedules` + `loops.timers` in one transaction, then wakes NATS.

use af_core::id::Uuid7;
use afd_api_wire::activity::ScheduleChange;
use afd_db::Precondition;
use jiff::Timestamp;
use sqlx::PgConnection;

use super::history::{Fact, Receipt};
use super::{CONTEXT_WRITE, NewSchedule, Refused, ScheduleCaps, Schedules};
use crate::{Result, Schedule, Source, error, sql};

impl Schedules {
    /// Creates a native schedule and arms its PostgreSQL timer in one transaction.
    ///
    /// # Errors
    /// Reports datastore or identifier errors. Capacity or ownership refusals
    /// return `Ok(Err(Refused))`.
    pub async fn create(
        &self,
        workspace: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
    ) -> Result<core::result::Result<Schedule, Refused>> {
        self.insert(workspace, None, new, now, None).await
    }

    pub(super) async fn insert(
        &self,
        workspace: &Uuid7,
        keyed: Option<&Uuid7>,
        new: NewSchedule<'_>,
        now: Timestamp,
        guard: Option<&dyn Precondition>,
    ) -> Result<core::result::Result<Schedule, Refused>> {
        crate::validate::max_iterations(new.max_iterations)
            .map_err(|invalid| error::ErrorKind::Invalid { invalid })?;
        let schedule_id = match keyed {
            Some(id) => id.clone(),
            None => self.mint(now)?,
        };
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(error::query(CONTEXT_WRITE))?;

        let owned: Option<Uuid7> = sqlx::query_scalar(sql::LOCK_FLEET_IN_WORKSPACE)
            .bind(new.fleet)
            .bind(workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_WRITE))?;
        if owned.is_none() {
            return Ok(Err(Refused::NoSuchFleet));
        }

        if let Some(earlier) = check_earlier(&mut tx, keyed, &schedule_id, &new, guard).await? {
            tx.commit().await.map_err(error::query(CONTEXT_WRITE))?;
            return Ok(earlier);
        }
        if let Some(guard) = guard
            && !guard
                .holds(&mut tx)
                .await
                .map_err(error::query(CONTEXT_WRITE))?
        {
            return Ok(Err(Refused::Unheld));
        }
        if let Some(refused) = check_caps(&mut tx, new.fleet, new.source, self.caps).await? {
            return Ok(Err(refused));
        }

        let Some(mut created) = insert_row(&mut tx, workspace, &new, &schedule_id).await? else {
            return Ok(Err(Refused::NoSuchFleet));
        };
        self.sync_timer_on(&mut tx, workspace, &mut created, now)
            .await?;

        let announcement = Receipt {
            schedule: &created,
            fact: Fact::Changed(ScheduleChange::Created),
        }
        .record_on(&mut tx, workspace)
        .await?;
        self.commit_activity(tx, announcement).await?;
        self.notify_timer_wake().await;
        let event = "schedule_mutated";
        let action = "created";
        let schedule_state = created.desired_status.as_str();
        tracing::info!(event, action, schedule_state);
        Ok(Ok(created))
    }
}

async fn check_earlier(
    tx: &mut PgConnection,
    keyed: Option<&Uuid7>,
    schedule_id: &Uuid7,
    new: &NewSchedule<'_>,
    guard: Option<&dyn Precondition>,
) -> Result<Option<core::result::Result<Schedule, Refused>>> {
    if keyed.is_none() {
        return Ok(None);
    }
    let Some(row) = sqlx::query_as::<_, Schedule>(sql::SELECT_ONE)
        .bind(schedule_id)
        .bind(new.fleet)
        .bind(None::<&Uuid7>)
        .fetch_optional(&mut *tx)
        .await
        .map_err(error::query(CONTEXT_WRITE))?
    else {
        return Ok(None);
    };
    if let Some(guard) = guard
        && !guard
            .holds(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_WRITE))?
    {
        return Ok(Some(Err(Refused::Unheld)));
    }
    Ok(Some(Ok(row)))
}

async fn check_caps(
    tx: &mut PgConnection,
    fleet: &Uuid7,
    source: Source,
    caps: ScheduleCaps,
) -> Result<Option<Refused>> {
    let (total, fleet_authored): (i64, i64) = sqlx::query_as(sql::COUNT_FOR_FLEET)
        .bind(fleet)
        .fetch_one(tx)
        .await
        .map_err(error::query(CONTEXT_WRITE))?;
    if source == Source::Fleet && fleet_authored >= i64::from(caps.max_fleet_authored_per_fleet) {
        return Ok(Some(Refused::FleetCapReached));
    }
    if total >= i64::from(caps.max_total_per_fleet) {
        return Ok(Some(Refused::TooMany));
    }
    Ok(None)
}

async fn insert_row(
    conn: &mut PgConnection,
    workspace: &Uuid7,
    new: &NewSchedule<'_>,
    schedule_id: &Uuid7,
) -> Result<Option<Schedule>> {
    sqlx::query_as::<_, Schedule>(sql::INSERT)
        .bind(schedule_id)
        .bind(new.fleet)
        .bind(new.source.as_str())
        .bind(new.cron)
        .bind(new.timezone)
        .bind(new.message)
        .bind(new.once)
        .bind(new.exact_timing)
        .bind(new.max_iterations)
        .bind(new.daemon)
        .bind(workspace)
        .fetch_optional(conn)
        .await
        .map_err(error::query(CONTEXT_WRITE))
}
