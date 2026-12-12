//! The one transaction a terminal report commits, and what it answers.
//!
//! Plain chat reports settle in one statement; durable tasks, subagents,
//! questions, and settled folds run inside an explicit transaction.

use af_core::id::Uuid7;
use afd_billing::Nanos;
use afd_billing::biller::Settlement;
use afd_turns::view::Closed;
use jiff::Timestamp;
use sqlx::PgConnection;

use crate::error::{Result, query};
use crate::run::delivery::Owing;
use crate::run::fold::Folds;
use crate::run::report::RunTokens;
use crate::run::runner_runs;
use crate::run::settle::Reported;
use crate::run::sql::report_statement::{ReportAnswer, ReportStatement, SettledReport};
use crate::run::store::Runs;
use crate::run::unanswered;
use crate::run::usage::Pricing;
use crate::run::verdict::Terminal;

mod question;
mod steps;

use self::steps::{Step, next_step, warn_unknown_reply};

/// What a query failure names this transaction as.
const CONTEXT_COMMIT: &str = "report commit";

/// Everything one terminal report writes.
#[derive(Debug)]
pub struct TerminalReport<'a> {
    /// The run being reported.
    pub run_id: &'a Uuid7,
    /// The runner that holds it.
    pub runner_id: &'a Uuid7,
    /// The run as the report read it: its fleet, workspace, payer and
    /// event, and the pricing facts its lines are guarded on.
    pub run: &'a Reported,
    /// The run's identifier as the work its usage lines name.
    pub run_key: &'a Uuid7,
    /// One line per provider request no renewal acknowledged.
    pub requests: &'a [af_wire::usage::RequestUsage],
    /// What the final slice is priced against.
    pub pricing: &'a Pricing,
    /// The run's ending, as the event row will carry it.
    pub outcome: Terminal<'a>,
    /// When the sandbox the run left parked for the fleet's next event lapses;
    /// none when the runner parks nothing.
    pub parked_until: Option<Timestamp>,
    /// Native task participant, prepared before taking report locks.
    pub durable_task_settlement: Option<crate::durable_task::DurableTaskSettlement<'a>>,
    /// The last folded message a completed model call read; its messages
    /// settle with this answer when the run succeeded.
    pub folded_through_sequence: Option<i64>,
    /// Optional diff overlay reported by a `share`-mode subagent on settle.
    pub share_overlay: Option<&'a af_wire::subagent_verb::ShareOverlay<'a>>,
    /// The instant every identifier this transaction mints is drawn at.
    pub now: Timestamp,
}

/// What the report's transaction decided.
#[derive(Debug)]
pub enum Committed {
    /// The report won its fence and every write committed.
    Settled {
        /// Authoritative retained sandbox deadline, absent for late reports.
        accepted_park: Option<Timestamp>,
        /// What the report's lines charged, its runtime line included.
        charged: Nanos,
        /// The run's token sums, this report's lines included.
        tokens: RunTokens,
        /// The row this report ended, for the frame the caller announces;
        /// `None` when the event was already terminal.
        closed: Option<Box<Closed>>,
        /// The delivery delivery this report newly owed, for the caller to
        /// wake the outbound workers about.
        owed: Option<Owing>,
        /// The task's notice, when its settlement replaced the answer.
        notice: Option<&'static str>,
        /// The folds this answer settled.
        folds: Folds,
        /// Whether this turn owns a row in `runner.checkpoint_heads`.
        has_checkpoint_head: bool,
    },
    /// This runner settled the run before; nothing was written.
    AlreadySettled,
    /// The run's fence moved; only the runner's known request lines were
    /// logged.
    Fenced {
        /// Those request lines, logged and still to be settled.
        settlement: Option<Box<Settlement>>,
    },
}

impl Runs {
    /// Commits a terminal report.
    ///
    /// A statement priced under facts the run no longer holds — its
    /// catalogue moved between the price read and the statement — writes
    /// nothing, and is run once more under the run's own facts.
    ///
    /// # Errors
    /// Reports an entropy source that could not mint an identifier and a
    /// datastore that would not answer, in which case nothing was written.
    pub async fn commit_report(&self, mut report: TerminalReport<'_>) -> Result<Committed> {
        let mut durable_task_settlement = report.durable_task_settlement.take();
        // Plain chat reports with no task, subagent, question, or settled folds
        // execute in a single autocommit statement.
        let autocommit = !report.run.durable_task
            && !report.run.is_subagent()
            && durable_task_settlement.is_none()
            && !report.outcome.verdict.waiting()
            && (report.folded_through_sequence.is_none() || !report.outcome.verdict.succeeded());
        let mut repriced: Option<Pricing> = None;
        loop {
            let pricing = repriced.as_ref().unwrap_or(report.pricing);
            let mut lease = if autocommit {
                steps::Lease::Autocommit(self.pool().acquire().await?)
            } else {
                steps::Lease::Tx(
                    sqlx::Transaction::begin(self.pool().acquire().await?, None)
                        .await
                        .map_err(query(CONTEXT_COMMIT))?,
                )
            };
            let answer = self
                .run_report_statement(lease.as_conn(), &report, pricing)
                .await?;
            match next_step(answer, repriced.is_some()) {
                Step::Settle(settled) => {
                    return match lease {
                        steps::Lease::Tx(tx) => {
                            Box::pin(self.settled(
                                tx,
                                &report,
                                *settled,
                                durable_task_settlement.take(),
                            ))
                            .await
                        }
                        steps::Lease::Autocommit(_) => Ok(steps::finish_plain(&report, *settled)),
                    };
                }
                Step::AlreadySettled => return Ok(Committed::AlreadySettled),
                Step::Reprice(held) => {
                    let posture = Pricing::posture_of(&held.posture)?;
                    lease.release().await?;
                    repriced = Some(
                        Pricing::load(
                            self.pool(),
                            posture,
                            &held.provider,
                            &held.model,
                            report.run_id.as_str(),
                        )
                        .await,
                    );
                }
                Step::KnownRequestsOnly => {
                    lease.release().await?;
                    let settlement = self
                        .record_known_requests(
                            report.runner_id,
                            report.run_key,
                            pricing,
                            report.requests,
                            report.now,
                        )
                        .await?;
                    return Ok(Committed::Fenced {
                        settlement: settlement.map(Box::new),
                    });
                }
            }
        }
    }

    /// The one report statement, priced under `pricing`.
    async fn run_report_statement(
        &self,
        connection: &mut PgConnection,
        report: &TerminalReport<'_>,
        pricing: &Pricing,
    ) -> Result<ReportAnswer> {
        let now = report.now;
        let lines = pricing.request_lines(report.run.run_created_at, now, report.requests)?;
        let line_ids = lines
            .iter()
            .map(|_line| self.entropy().uuid7(now))
            .collect::<core::result::Result<Vec<_>, _>>()?;
        let [runtime_line_id, delivery_id, delivery_receipt] =
            [(); 3].map(|()| self.entropy().uuid7(now));
        let (runtime_line_id, delivery_id, delivery_receipt) =
            (runtime_line_id?, delivery_id?, delivery_receipt?);
        let outcome = &report.outcome;
        let run = report.run;
        let failure_reason = outcome.verdict.label();
        let notice = outcome
            .verdict
            .failed()
            .then(|| unanswered::failed_run(&run.fleet_id, failure_reason.as_deref()));
        let (host_digest, host_connection) = self.host_proof(report.runner_id);
        ReportStatement {
            run_id: report.run_id,
            runner_id: report.runner_id,
            fleet_id: &run.fleet_id,
            workspace_id: &run.workspace_id,
            stopped: outcome.verdict.stopped(),
            posture: pricing.posture().as_str(),
            provider: pricing.provider(),
            model: pricing.model(),
            catalogue_version: pricing.catalogue_version(),
            lines: &lines,
            line_ids: &line_ids,
            runtime_price: pricing.runtime_price(now),
            runtime_line_id: &runtime_line_id,
            status: outcome.verdict.status(),
            response_text: outcome.response_text,
            tokens: outcome.tokens,
            wall_ms: outcome.wall_ms,
            failure_reason,
            failure_detail: outcome.verdict.detail(),
            tool_calls: outcome.tool_calls,
            parked_until: report.parked_until,
            sandbox_idle_park: self.clock().sandbox_idle_park(),
            host_digest,
            host_connection,
            delivery_id: &delivery_id,
            delivery_receipt: &delivery_receipt,
            unanswered_notice: notice.as_deref(),
        }
        .run(connection)
        .await
    }

    /// A settled report: a durable task's model spend and settlement, the
    /// folds, then the commit.
    async fn settled(
        &self,
        mut transaction: sqlx::Transaction<'_, sqlx::Postgres>,
        report: &TerminalReport<'_>,
        settled: SettledReport,
        durable_task_settlement: Option<crate::durable_task::DurableTaskSettlement<'_>>,
    ) -> Result<Committed> {
        let (notice, stop_report) = self
            .settle_durable_task_in_tx(&mut transaction, report, &settled, durable_task_settlement)
            .await?;
        if settled.owed.is_none() {
            warn_unknown_reply(report.run, settled.reply_provider.as_deref());
        }
        let mut settled = settled;
        let question_raised = self
            .maybe_raise_question(&mut transaction, report, &mut settled)
            .await?;
        let subagent_rollup = self
            .rollup_reported_subagent(&mut transaction, report, settled.model_nanos)
            .await?;
        let succeeded = report.outcome.verdict.succeeded();
        let read_through = report.folded_through_sequence.filter(|_| succeeded);
        let answer = notice.unwrap_or(report.outcome.response_text);
        let folds = self
            .settle_folds(
                &mut transaction,
                report.run,
                report.run_id,
                read_through,
                answer,
            )
            .await?;
        let staged = match stop_report {
            Some(stop) => {
                let staged = stop
                    .stage_after_run(self, &mut transaction, question_raised)
                    .await?;
                Some((stop, staged))
            }
            None => None,
        };
        transaction.commit().await.map_err(query(CONTEXT_COMMIT))?;
        self.finish_after_commit(report, question_raised, subagent_rollup.as_ref(), staged)
            .await;
        Ok(Committed::Settled {
            accepted_park: settled.accepted_park,
            charged: settled.charged,
            tokens: settled.tokens,
            closed: settled.closed.map(Box::new),
            owed: settled.owed.map(|delivery| Owing { delivery }),
            notice,
            folds,
            has_checkpoint_head: settled.has_checkpoint_head,
        })
    }

    async fn maybe_raise_question(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        report: &TerminalReport<'_>,
        settled: &mut SettledReport,
    ) -> Result<bool> {
        // Subagents escalate `Ending::Waiting` back to their parent lane via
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

    async fn finish_after_commit(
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
