//! The steps a terminal report takes around its one statement: what to do with
//! the statement's answer, how a statement that wrote nothing lets go of its
//! connection, and where a task's notice and an unknown reply connector land.

use af_core::id::Uuid7;
use sqlx::PgConnection;

use super::{CONTEXT_COMMIT, TerminalReport};
use crate::error::{Result, query};
use crate::run::settle::Reported;
use crate::run::sql::report_statement::{HeldFacts, ReportAnswer, SettledReport};
use crate::run::store::Runs;

/// Logged when a stored reply connector names no connector this build knows.
const EVENT_REPLY_PROVIDER_UNKNOWN: &str = "report_reply_provider_unknown";

/// What a report does after one run of its statement.
#[derive(Debug)]
pub(super) enum Step {
    /// Every write landed; the task and folds follow in the transaction.
    Settle(Box<SettledReport>),
    /// This runner settled the run before.
    AlreadySettled,
    /// The run holds pricing facts other than the ones bound: price again
    /// under these and rerun, once.
    Reprice(HeldFacts),
    /// The fence moved, or the catalogue moved again under the rerun: only the
    /// runner's known request lines are logged, and the run is
    /// left to its own renewal or expiry.
    KnownRequestsOnly,
}

/// The step after `answer`, when `repriced` says whether this is the rerun.
///
/// A catalogue edited between the price read and the statement costs one
/// rerun, for every run (the spec's failure table). A second miss means a
/// second edit inside one report; settling under a third read would not be
/// more right, so the report stops at its known lines.
pub(super) fn next_step(answer: ReportAnswer, repriced: bool) -> Step {
    match answer {
        ReportAnswer::Settled(settled) => Step::Settle(settled),
        ReportAnswer::AlreadySettled => Step::AlreadySettled,
        ReportAnswer::Repriced(held) if !repriced => Step::Reprice(held),
        ReportAnswer::Repriced(_) | ReportAnswer::Fenced => Step::KnownRequestsOnly,
    }
}

/// Ends a statement that wrote nothing before the caller takes another
/// connection: a dropped transaction's rollback waits for its connection's
/// next use, and the connection is still held, so the thread and run locks it
/// took would block the caller's own next statement on the same run.
pub(super) async fn release(transaction: sqlx::Transaction<'_, sqlx::Postgres>) -> Result<()> {
    transaction.rollback().await.map_err(query(CONTEXT_COMMIT))
}

/// Puts a task's notice where the run's answer was: the event, the session
/// and the answer owed. It replaces what the report owed, a failed run's
/// unanswered notice included, and is owed fresh for a clean run that wrote
/// nothing.
pub(super) async fn apply_notice(
    connection: &mut PgConnection,
    report: &TerminalReport<'_>,
    notice: Option<&str>,
    resolved_tool_calls: Option<&str>,
    (delivery_id, receipt): &(Uuid7, Uuid7),
) -> Result<()> {
    let outcome = &report.outcome;
    let final_answer = notice.unwrap_or(outcome.response_text);
    let failure_reason = outcome.verdict.label();
    let _events: i64 = sqlx::query_scalar(crate::run::sql::report_statement::APPLY_REPORT_NOTICE)
        .bind(&report.run.fleet_id)
        .bind(&report.run.turn_id)
        .bind(final_answer)
        .bind(delivery_id)
        .bind(receipt)
        .bind(
            afd_connector::Provider::ALL
                .iter()
                .map(|provider| provider.id())
                .collect::<Vec<_>>(),
        )
        .bind(outcome.verdict.status())
        .bind(outcome.tokens)
        .bind(outcome.wall_ms)
        .bind(failure_reason.as_deref())
        .bind(outcome.verdict.detail())
        .bind(resolved_tool_calls.or(outcome.tool_calls))
        .bind(af_core::turn::status::RECEIVED)
        .bind(notice.is_some())
        .bind(af_wire::output_verb::OutputMode::QuietOk.as_str())
        .bind(notice.is_none() && crate::run::output::is_quiet_no_action(final_answer))
        .bind(afd_turns::Producer::PROACTIVE_OUTPUT.as_slice())
        .fetch_one(connection)
        .await
        .map_err(query(CONTEXT_COMMIT))?;
    Ok(())
}

/// Connection mode for a report attempt: autocommit for plain chat reports,
/// explicit transaction when follow-up statements share the commit.
pub(super) enum Lease {
    Autocommit(sqlx::pool::PoolConnection<sqlx::Postgres>),
    Tx(sqlx::Transaction<'static, sqlx::Postgres>),
}

impl Lease {
    pub(super) fn as_conn(&mut self) -> &mut PgConnection {
        match self {
            Self::Autocommit(conn) => conn,
            Self::Tx(tx) => tx,
        }
    }

    /// Returns the connection to the pool before a follow-up pool acquire.
    pub(super) async fn release(self) -> Result<()> {
        match self {
            Self::Autocommit(conn) => {
                drop(conn);
                Ok(())
            }
            Self::Tx(tx) => release(tx).await,
        }
    }
}

/// Completes a plain chat report committed via autocommit (no task, question,
/// or folds).
pub(super) fn finish_plain(
    report: &TerminalReport<'_>,
    settled: SettledReport,
) -> super::Committed {
    if settled.owed.is_none() {
        warn_unknown_reply(report.run, settled.reply_provider.as_deref());
    }
    crate::run::runner_runs::reported(
        report.runner_id,
        report.outcome.verdict.succeeded() || report.outcome.verdict.sleeping(),
    );
    super::Committed::Settled {
        accepted_park: settled.accepted_park,
        charged: settled.charged,
        tokens: settled.tokens,
        closed: settled.closed.map(Box::new),
        owed: settled.owed.map(|delivery| super::Owing { delivery }),
        notice: None,
        folds: super::Folds::default(),
    }
}

/// Logs a stored reply connector no connector of this build names: the
/// answer is owed nowhere, as the read used to log.
pub(super) fn warn_unknown_reply(run: &Reported, stored: Option<&str>) {
    let Some(stored) = stored else {
        return;
    };
    if afd_connector::Provider::parse(stored).is_some() {
        return;
    }
    let fleet_id = run.fleet_id.as_str();
    let agentsfleet_turn_id = run.turn_id.as_str();
    {
        let (event, message) = (
            &EVENT_REPLY_PROVIDER_UNKNOWN,
            format_args!("the recorded connector names no connector; the answer is owed nowhere"),
        );
        tracing::warn!(message, fleet_id, agentsfleet_turn_id, event);
    };
}

impl Runs {
    /// Records durable-task model usage, settles the task verdict, and applies any task notice.
    pub(super) async fn settle_durable_task_in_tx(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        report: &TerminalReport<'_>,
        settled: &SettledReport,
        durable_task_settlement: Option<crate::durable_task::DurableTaskSettlement<'_>>,
    ) -> Result<(
        Option<&'static str>,
        Option<crate::durable_task::stop_report::StopReport>,
    )> {
        if !settled.has_durable_task {
            return Ok((None, None));
        }
        crate::durable_task::usage::record(transaction, report.run_key, settled.model_nanos)
            .await?;
        let settled_task = crate::durable_task::settle_report(
            transaction,
            report.run_key,
            report.runner_id,
            durable_task_settlement,
            report.outcome.verdict.waiting(),
            report.outcome.response_text,
        )
        .await?;
        let owed = (
            self.entropy().uuid7(report.now)?,
            self.entropy().uuid7(report.now)?,
        );
        apply_notice(
            transaction,
            report,
            settled_task.notice,
            settled.resolved_tool_calls.as_deref(),
            &owed,
        )
        .await?;
        Ok((settled_task.notice, settled_task.stop_report))
    }
}

#[cfg(test)]
mod tests {
    use super::{Step, next_step};
    use crate::run::report::RunTokens;
    use crate::run::sql::report_statement::{HeldFacts, ReportAnswer, SettledReport};

    fn held() -> HeldFacts {
        HeldFacts {
            posture: "platform".to_owned(),
            provider: "anthropic".to_owned(),
            model: "claude-opus-5-5".to_owned(),
            catalogue_version: 2,
        }
    }

    fn settled() -> ReportAnswer {
        ReportAnswer::Settled(Box::new(SettledReport {
            accepted_park: None,
            has_durable_task: false,
            closed: None,
            owed: None,
            reply_provider: None,
            resolved_tool_calls: None,
            tokens: RunTokens::default(),
            charged: afd_billing::Nanos::from_i64(0),
            model_nanos: afd_billing::Nanos::from_i64(0),
        }))
    }

    #[test]
    fn a_settled_answer_settles_on_either_run() {
        for repriced in [false, true] {
            assert!(matches!(next_step(settled(), repriced), Step::Settle(_)));
        }
    }

    #[test]
    fn an_answer_settled_before_writes_nothing_on_either_run() {
        for repriced in [false, true] {
            assert!(matches!(
                next_step(ReportAnswer::AlreadySettled, repriced),
                Step::AlreadySettled
            ));
        }
    }

    #[test]
    fn a_first_reprice_reruns_under_the_runs_own_facts() {
        assert!(matches!(
            next_step(ReportAnswer::Repriced(held()), false),
            Step::Reprice(facts) if facts == held()
        ));
    }

    #[test]
    fn a_second_reprice_stops_at_the_known_lines() {
        assert!(matches!(
            next_step(ReportAnswer::Repriced(held()), true),
            Step::KnownRequestsOnly
        ));
    }

    #[test]
    fn a_moved_fence_stops_at_the_known_lines_on_either_run() {
        for repriced in [false, true] {
            assert!(matches!(
                next_step(ReportAnswer::Fenced, repriced),
                Step::KnownRequestsOnly
            ));
        }
    }
}
