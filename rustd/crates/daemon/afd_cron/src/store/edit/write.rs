//! Conditional (`If-Match`) edit updating `fleet.schedules` and `loops.timers` atomically.

use super::{EditRequest, input, sql};
use crate::store::history::{Fact, Receipt};
use crate::{Result, Schedule, Schedules, error};
use af_core::id::Uuid7;
use jiff::Timestamp;

const CONTEXT: &str = "conditionally edit a schedule";

impl Schedules {
    /// Replaces schedule intent and resyncs its `loops.timers` row on one transaction.
    ///
    /// # Errors
    /// Refuses hidden resources, stale/missing tags, empty patches, and invalid fields.
    pub async fn edit(&self, request: EditRequest<'_>, now: Timestamp) -> Result<Schedule> {
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(error::query(CONTEXT))?;
        let row = super::guard::lock(&mut tx, &request).await?;
        let replaced = input::replacement(&row, request.patch)?;
        sqlx::query(sql::UPDATE)
            .bind(request.schedule)
            .bind(&replaced.cron)
            .bind(&replaced.timezone)
            .bind(&replaced.message)
            .bind(replaced.status.as_str())
            .bind(replaced.exact_timing)
            .bind(replaced.max_iterations)
            .bind(replaced.daemon)
            .bind(request.fleet)
            .execute(&mut *tx)
            .await
            .map_err(error::query(CONTEXT))?;
        let mut edited = sqlx::query_as::<_, Schedule>(crate::sql::SELECT_ONE)
            .bind(request.schedule)
            .bind(request.fleet)
            .bind(None::<&Uuid7>)
            .fetch_one(&mut *tx)
            .await
            .map_err(error::query(CONTEXT))?;
        self.sync_timer_on(&mut tx, request.workspace, &mut edited, now)
            .await?;
        let status = (edited.desired_status != row.desired_status).then_some(edited.desired_status);
        let announcement = Receipt {
            schedule: &edited,
            fact: Fact::mutation(status),
        }
        .record_on(&mut tx, request.workspace)
        .await?;
        self.commit_activity(tx, announcement).await?;
        self.notify_timer_wake().await;
        let event = "schedule_mutated";
        let action = "updated";
        let schedule_state = edited.desired_status.as_str();
        tracing::info!(event, action, schedule_state);
        Ok(edited)
    }
}
