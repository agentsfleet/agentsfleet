//! Partial updates and direct native deletion for `fleet.schedules`.

use af_core::id::Uuid7;
use afd_db::Precondition;
use jiff::Timestamp;

use super::history::{Fact, Receipt};
use super::{CONTEXT_WRITE, Change, Refused, Schedules};
use crate::{Result, Schedule, error, sql};

impl Schedules {
    /// Applies `change` to `schedule` within `workspace` and resyncs `loops.timers`
    /// in the same PostgreSQL transaction.
    ///
    /// # Errors
    /// Propagates datastore or identifier errors.
    pub async fn change_in_workspace(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
    ) -> Result<Option<Schedule>> {
        let result = self
            .apply_change(Some(workspace), fleet, schedule, change, now, None)
            .await?;
        Ok(result.ok().flatten())
    }

    /// Deletes `schedule` directly from `fleet.schedules` (cascading `loops.timers`)
    /// within `workspace`, returning `true` when a row was removed.
    ///
    /// # Errors
    /// Propagates datastore errors.
    pub async fn delete_in_workspace(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
    ) -> Result<bool> {
        let result = self
            .apply_delete(Some(workspace), fleet, schedule, None)
            .await?;
        Ok(result.unwrap_or(false))
    }

    pub(super) async fn apply_change(
        &self,
        workspace: Option<&Uuid7>,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
        guard: Option<&dyn Precondition>,
    ) -> Result<core::result::Result<Option<Schedule>, Refused>> {
        crate::validate::check_max_iterations(change.max_iterations)?;
        let scope = self.history_transaction(fleet).await?;
        let mut tx = scope.transaction;
        if let Some(guard) = guard
            && !guard
                .holds(&mut tx)
                .await
                .map_err(error::query(CONTEXT_WRITE))?
        {
            return Ok(Err(Refused::Unheld));
        }
        let Some(owner_workspace) = scope.workspace else {
            return Ok(Ok(None));
        };
        if workspace.is_some_and(|w| *w != owner_workspace) {
            return Ok(Ok(None));
        }
        let Some(mut updated) = sqlx::query_as::<_, Schedule>(sql::UPDATE_CHANGE)
            .bind(schedule)
            .bind(fleet)
            .bind(change.cron)
            .bind(change.timezone)
            .bind(change.message)
            .bind(change.desired_status.map(crate::DesiredStatus::as_str))
            .bind(change.exact_timing)
            .bind(change.max_iterations)
            .bind(change.daemon)
            .bind(workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_WRITE))?
        else {
            return Ok(Ok(None));
        };
        self.sync_timer_on(&mut tx, &owner_workspace, &mut updated, now)
            .await?;
        let announcement = Receipt {
            schedule: &updated,
            fact: Fact::mutation(change.desired_status),
        }
        .record_on(&mut tx, &owner_workspace)
        .await?;
        self.commit_activity(tx, announcement).await?;
        self.notify_timer_wake().await;
        let event = "schedule_mutated";
        let action = "updated";
        let schedule_state = updated.desired_status.as_str();
        tracing::info!(event, action, schedule_state);
        Ok(Ok(Some(updated)))
    }

    pub(super) async fn apply_delete(
        &self,
        workspace: Option<&Uuid7>,
        fleet: &Uuid7,
        schedule: &Uuid7,
        guard: Option<&dyn Precondition>,
    ) -> Result<core::result::Result<bool, Refused>> {
        let scope = self.history_transaction(fleet).await?;
        let mut tx = scope.transaction;
        if let Some(guard) = guard
            && !guard
                .holds(&mut tx)
                .await
                .map_err(error::query(CONTEXT_WRITE))?
        {
            return Ok(Err(Refused::Unheld));
        }
        let Some(owner_workspace) = scope.workspace else {
            return Ok(Ok(false));
        };
        if workspace.is_some_and(|w| *w != owner_workspace) {
            return Ok(Ok(false));
        }
        let Some(deleted) = sqlx::query_as::<_, Schedule>(sql::DELETE_ONE)
            .bind(schedule)
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_WRITE))?
        else {
            if crate::timer::TimerStore::cancel_bare_on(&mut tx, fleet, schedule).await? {
                tx.commit().await.map_err(error::query(CONTEXT_WRITE))?;
                return Ok(Ok(true));
            }
            return Ok(Ok(false));
        };
        let announcement = Receipt {
            schedule: &deleted,
            fact: Fact::Removed,
        }
        .record_on(&mut tx, &owner_workspace)
        .await?;
        self.commit_activity(tx, announcement).await?;
        let event = "schedule_mutated";
        let action = "deleted";
        let schedule_state = deleted.desired_status.as_str();
        tracing::info!(event, action, schedule_state);
        Ok(Ok(true))
    }
}
