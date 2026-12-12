//! Question escalation and post-commit notifications for settled reports.

use crate::error::Result;
use crate::run::runner_runs;
use crate::run::sql::report_statement::SettledReport;
use crate::run::store::Runs;

use super::TerminalReport;

impl Runs {
    pub(super) async fn maybe_raise_question(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        report: &TerminalReport<'_>,
        settled: &mut SettledReport,
    ) -> Result<Option<jiff::Timestamp>> {
        // Subagents escalate `Ending::Waiting` back to their parent thread via
        // `subagent_msg` instead of raising a human `QUESTION_PENDING` gate.
        if !report.outcome.verdict.waiting() || report.run.is_subagent() {
            return Ok(None);
        }
        let Some(closed) = settled.closed.as_mut() else {
            return Ok(None);
        };
        let raised = self
            .raise_question(
                transaction,
                report.run,
                report.outcome.response_text,
                report.now,
            )
            .await?;
        if raised.is_some() {
            closed.pending_approvals = closed.pending_approvals.saturating_add(1);
        }
        Ok(raised)
    }

    pub(super) async fn finish_after_commit(
        &self,
        report: &TerminalReport<'_>,
        question_raised: bool,
        subagent_rollup: Option<&crate::subagent::RollupOutcome>,
        staged: Option<(
            crate::durable_task::stop_report::StopReport,
            crate::durable_task::stop_report::StagedReport,
        )>,
    ) {
        if question_raised {
            afd_cron::TimerStore::publish_wake(&self.streams()).await;
        }
        if let Some(rollup) = subagent_rollup {
            self.publish_rollup_outcome(rollup).await;
        }
        if let Some((stop, staged)) = staged {
            stop.confirm_after_run(self, staged).await;
        }
        runner_runs::reported(
            report.runner_id,
            report.outcome.verdict.succeeded() || report.outcome.verdict.sleeping(),
        );
    }
}
