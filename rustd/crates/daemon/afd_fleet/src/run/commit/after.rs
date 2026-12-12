//! Question escalation and post-commit notifications for settled reports.

use crate::error::Result;
use crate::run::runner_runs;
use crate::run::sql::report_statement::SettledReport;
use crate::run::store::Runs;

use super::{TerminalReport, question};

impl Runs {
    pub(super) async fn maybe_raise_question(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        report: &TerminalReport<'_>,
        settled: &mut SettledReport,
    ) -> Result<bool> {
        // Subagents escalate `Ending::Waiting` back to their parent thread via
        // `subagent_msg` instead of raising a human `QUESTION_PENDING` gate.
        if !report.outcome.verdict.waiting() || report.run.is_subagent() {
            return Ok(false);
        }
        let Some(closed) = settled.closed.as_mut() else {
            return Ok(false);
        };
        let raised = self
            .raise_question(
                transaction,
                report.run,
                report.outcome.response_text,
                report.now,
            )
            .await?;
        if raised {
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
            let fire_at = af_core::clock::after(report.now, question::QUESTION_DEADLINE);
            afd_cron::TimerStore::new(self.pool().clone(), self.streams(), self.entropy().clone())
                .arm_system_timer(afd_cron::TimerType::ApprovalSweep, fire_at)
                .await;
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
