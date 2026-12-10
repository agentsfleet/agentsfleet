//! One schedule row, decoded by column name.

use af_core::id::Uuid7;
use jiff::Timestamp;
use sqlx::FromRow;
use sqlx::postgres::PgRow;

use crate::model::{DesiredStatus, Schedule, Source};

const COL_SOURCE: &str = "source";
const COL_DESIRED_STATUS: &str = "desired_status";

#[derive(Debug, FromRow)]
struct ScheduleRow {
    id: Uuid7,
    fleet_id: Uuid7,
    source: String,
    cron_expression: String,
    timezone: String,
    message: String,
    once: bool,
    exact_timing: bool,
    max_iterations: Option<i32>,
    daemon: bool,
    desired_status: String,
    resource_version: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    created_at: Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    updated_at: Timestamp,
    next_fire_at: Option<jiff_sqlx::Timestamp>,
}

fn unreadable(column: &'static str) -> sqlx::Error {
    sqlx::Error::ColumnDecode {
        index: column.to_owned(),
        source: format!("{column} is not a value this build can read").into(),
    }
}

impl ScheduleRow {
    fn parse(self) -> sqlx::Result<Schedule> {
        Ok(Schedule {
            schedule_id: self.id,
            fleet_id: self.fleet_id,
            source: Source::parse(&self.source).ok_or_else(|| unreadable(COL_SOURCE))?,
            cron: self.cron_expression,
            timezone: self.timezone,
            message: self.message,
            once: self.once,
            exact_timing: self.exact_timing,
            max_iterations: self.max_iterations,
            daemon: self.daemon,
            desired_status: DesiredStatus::parse(&self.desired_status)
                .ok_or_else(|| unreadable(COL_DESIRED_STATUS))?,
            resource_version: self.resource_version,
            created_at: self.created_at,
            updated_at: self.updated_at,
            next_fire_at: self.next_fire_at.map(jiff_sqlx::Timestamp::to_jiff),
        })
    }
}

impl FromRow<'_, PgRow> for Schedule {
    fn from_row(row: &PgRow) -> sqlx::Result<Self> {
        ScheduleRow::from_row(row)?.parse()
    }
}

#[cfg(test)]
mod tests;
