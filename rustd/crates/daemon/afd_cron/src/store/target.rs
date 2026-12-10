//! A signed callback resolves its schedule and fleet together.

use super::{CONTEXT_READ, FireTarget, Schedules};
use crate::error::{self, COLUMN_DESIRED_STATUS};
use crate::{DesiredStatus, Result, sql};
use af_core::id::Uuid7;
use afd_db::Db;

/// What [`sql::FIRE_TARGET`] answers, by column name, before its words are
/// read.
#[derive(Debug, sqlx::FromRow)]
struct FireRow {
    scheduled_at: Option<jiff_sqlx::Timestamp>,
    /// The fleet to wake, as text.
    fleet_id: Uuid7,
    /// The fleet's workspace, as text.
    workspace_id: Uuid7,
    /// What the fleet is asked to do.
    message: String,
    cron_expression: String,
    timezone: String,
    /// Whether the schedule retires after this fire.
    once: bool,
    /// The schedule's intent word.
    desired_status: String,
    /// The fleet's own status word.
    status: String,
}

impl FireRow {
    /// The target this row names; ids and the intent word parse here.
    fn parse(self) -> Result<FireTarget> {
        Ok(FireTarget {
            scheduled_at: self.scheduled_at.map(jiff_sqlx::Timestamp::to_jiff),
            fleet: self.fleet_id.clone(),
            workspace: self.workspace_id.clone(),
            message: self.message,
            description: crate::run::describe(&self.cron_expression, &self.timezone),
            once: self.once,
            desired_status: DesiredStatus::parse(&self.desired_status)
                .ok_or_else(|| error::row_unreadable(COLUMN_DESIRED_STATUS))?,
            fleet_status: self.status,
        })
    }
}

/// Resolves a schedule's fire metadata on `database`, returning `Ok(None)` when
/// the schedule was deleted before the timer fired.
pub(crate) async fn load_fire_target(
    database: &Db,
    schedule: &Uuid7,
) -> Result<Option<FireTarget>> {
    let mut connection = database.acquire().await?;
    sqlx::query_as::<_, FireRow>(sql::FIRE_TARGET)
        .bind(schedule)
        .fetch_optional(connection.as_mut())
        .await
        .map_err(error::query(CONTEXT_READ))?
        .map(FireRow::parse)
        .transpose()
}

impl Schedules {
    /// What a signed fire resolves to.
    ///
    /// `Ok(None)` for a schedule this daemon has no row for — a callback the
    /// external scheduler kept after the schedule was deleted. Dropped rather
    /// than refused: the sender is correctly configured and acting on what it
    /// was last told.
    ///
    /// # Errors
    /// As [`Self::list`].
    pub async fn fire_target(&self, schedule: &Uuid7) -> Result<Option<FireTarget>> {
        load_fire_target(&self.database, schedule).await
    }
}
