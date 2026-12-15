//! A refused report must not leave its run holding the lane.

use af_core::error_code::Coded as _;
use af_core::id::Uuid7;
use afd_bus::wake;

use crate::run::sql::{self, queue};
use crate::run::store::Runs;

use super::TerminalReport;

/// The lane of a refused report's run was freed for the work waiting behind it.
const EVENT_LANE_FREED: &str = "refused_report_lane_freed";
/// The refusal could not free the lane; the run stays until its connection ends.
const EVENT_LANE_FREE_FAILED: &str = "refused_report_lane_free_failed";

impl Runs {
    /// Frees the lane of a run whose report was refused, when that run still holds it
    /// and its turn was settled without it.
    ///
    /// The refusal wrote nothing, and the runner has dropped the run, so nothing
    /// else will end it while the runner's connection lives: the reaper judges
    /// only connectionless and closed-connection attempts. A run a later
    /// assignment superseded does not hold the lane, and a run whose turn is
    /// still open keeps it, because that report can be retried.
    ///
    /// Best effort: a failure here is logged and never replaces the refusal the
    /// runner is owed.
    pub(super) async fn free_refused_lane(&self, report: &TerminalReport<'_>) {
        if let Err(failure) = self.try_free_refused_lane(report).await {
            let logged = failure.logged();
            let (error_code, reason) = (logged.error_code, logged.reason);
            let fleet_id = report.run.fleet_id.as_str();
            let run_id = report.run_key.as_str();
            let event = EVENT_LANE_FREE_FAILED;
            tracing::warn!(error_code, fleet_id, run_id, reason, event);
        }
    }

    async fn try_free_refused_lane(&self, report: &TerminalReport<'_>) -> crate::Result<()> {
        let abandoned: Option<Uuid7> = sqlx::query_scalar(queue::ABANDON_REFUSED_RUN)
            .bind(report.run_key)
            .bind(report.runner_id)
            .bind(report.run.fence.as_i64())
            .bind(sql::RUN_STATUS_ACTIVE)
            .fetch_optional(&mut *self.pool().acquire().await?)
            .await
            .map_err(crate::error::query(CONTEXT))?;
        if abandoned.is_none() {
            return Ok(());
        }
        let fleets = self.reap_expired_run(report.run_key).await?;
        let freed = fleets.len();
        for fleet_id in fleets {
            wake::publish(&self.streams(), fleet_id).await;
        }
        let fleet_id = report.run.fleet_id.as_str();
        let run_id = report.run_key.as_str();
        let event = EVENT_LANE_FREED;
        tracing::warn!(fleet_id, run_id, freed, event);
        Ok(())
    }
}

/// What a query failure names this statement as.
const CONTEXT: &str = "free a refused report's lane";
