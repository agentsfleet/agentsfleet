//! The steps a terminal report takes around its one statement: what to do with
//! the statement's answer, how a statement that wrote nothing lets go of its
//! connection, and where a task's notice and an unknown reply app land.

use std::borrow::Cow;

use af_core::id::Uuid7;
use sqlx::PgConnection;

use super::{CONTEXT_COMMIT, TerminalReport};
use crate::error::{Result, query};
use crate::run::settle::Reported;
use crate::run::sql::report_statement::{HeldFacts, ReportAnswer, SettledReport};
use crate::run::store::Runs;
use crate::run::usage::Pricing;

/// Logged when a stored reply app names no app this build knows.
const EVENT_REPLY_PROVIDER_UNKNOWN: &str = "report_reply_provider_unknown";

/// What a report does after one run of its statement.
#[derive(Debug)]
pub(super) enum Step {
    /// Every write landed; the task and folds follow in the transaction.
    Settle(Box<SettledReport>),
    /// This runner settled the run before.
    AlreadySettled,
    /// The run holds pricing facts other than the ones bound: price again
    /// under these and rerun.
    Reprice(HeldFacts),
    /// The fence moved, or the run's turn was settled without it: only the
    /// runner's known request lines are logged. A run whose turn is settled is
    /// ended and its lane freed; any other is left to its own renewal or expiry.
    KnownRequestsOnly,
}

/// The step after `answer` to a statement priced under `bound`.
///
/// Every catalogue edit that lands between a price read and its statement costs
/// one rerun: a refused report loses a finished answer, and publishing a price
/// list edits the catalogue once per model. A statement that wrote nothing under
/// the run's own facts was refused for something no price can mend.
pub(super) fn next_step(answer: ReportAnswer, bound: &Pricing) -> Step {
    match answer {
        ReportAnswer::Settled(settled) => Step::Settle(settled),
        ReportAnswer::AlreadySettled => Step::AlreadySettled,
        ReportAnswer::Repriced(held) if !bound.is_priced_as(&held) => Step::Reprice(held),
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
            afd_app::Provider::ALL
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
        .bind(report.effort_fallback.map(sqlx::types::Json))
        .fetch_one(connection)
        .await
        .map_err(query(CONTEXT_COMMIT))?;
    Ok(())
}

/// Connection mode for a report attempt: autocommit for plain chat reports,
/// explicit transaction when follow-up statements share the commit.
pub(super) enum Conn {
    Autocommit(sqlx::pool::PoolConnection<sqlx::Postgres>),
    Tx(sqlx::Transaction<'static, sqlx::Postgres>),
}

impl Conn {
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
        has_checkpoint_head: settled.has_checkpoint_head,
        turn_request_json: settled.turn_request_json,
        memory_publishes_workspace: settled.memory_publishes_workspace,
    }
}

/// Logs a stored reply app no app of this build names: the
/// answer is owed nowhere, as the read used to log.
pub(super) fn warn_unknown_reply(run: &Reported, stored: Option<&str>) {
    let Some(stored) = stored else {
        return;
    };
    if afd_app::Provider::parse(stored).is_some() {
        return;
    }
    let fleet_id = run.fleet_id.as_str();
    let agentsfleet_turn_id = run.turn_id.as_str();
    {
        let (event, message) = (
            &EVENT_REPLY_PROVIDER_UNKNOWN,
            format_args!("the recorded app names no app; the answer is owed nowhere"),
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
        Option<Cow<'static, str>>,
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
            crate::durable_task::RunEnd {
                verdict: report.outcome.verdict,
                answer_text: report.outcome.response_text,
            },
        )
        .await?;
        let owed = (
            self.entropy().uuid7(report.now)?,
            self.entropy().uuid7(report.now)?,
        );
        apply_notice(
            transaction,
            report,
            settled_task.notice.as_deref(),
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
    use crate::run::usage::Pricing;
    use afd_billing::rates::Posture;

    fn held(catalogue_version: i64) -> HeldFacts {
        HeldFacts {
            posture: Posture::Platform.as_str().to_owned(),
            provider: "anthropic".to_owned(),
            model: "claude-opus-5-5".to_owned(),
            catalogue_version,
        }
    }

    /// The pricing a report bound, read at `catalogue_version` when it was read
    /// at any.
    async fn bound(catalogue_version: impl Into<Option<i64>>) -> Pricing {
        let held = held(0);
        Pricing::load(
            &crate::run::test_dead::database(),
            Posture::Platform,
            &held.provider,
            &held.model,
            "run-fixture",
        )
        .await
        .looked_up_at(catalogue_version.into())
    }

    fn settled() -> ReportAnswer {
        ReportAnswer::Settled(Box::new(SettledReport {
            accepted_park: None,
            has_durable_task: false,
            has_checkpoint_head: false,
            closed: None,
            owed: None,
            reply_provider: None,
            turn_request_json: None,
            memory_publishes_workspace: false,
            resolved_tool_calls: None,
            tokens: RunTokens::default(),
            charged: afd_billing::Nanos::from_i64(0),
            model_nanos: afd_billing::Nanos::from_i64(0),
        }))
    }

    #[tokio::test]
    async fn a_settled_report_settles_and_a_repeat_writes_nothing() {
        let bound = bound(2).await;
        assert!(matches!(next_step(settled(), &bound), Step::Settle(_)));
        assert!(matches!(
            next_step(ReportAnswer::AlreadySettled, &bound),
            Step::AlreadySettled
        ));
    }

    #[tokio::test]
    async fn every_catalogue_edit_reruns_under_the_runs_own_facts() {
        for version in [3, 4, 5] {
            assert!(matches!(
                next_step(ReportAnswer::Repriced(held(version)), &bound(version - 1).await),
                Step::Reprice(facts) if facts == held(version)
            ));
        }
    }

    #[tokio::test]
    async fn a_run_under_another_posture_provider_or_model_is_priced_again() {
        let other = "another".to_owned();
        for facts in [
            HeldFacts {
                posture: other.clone(),
                ..held(2)
            },
            HeldFacts {
                provider: other.clone(),
                ..held(2)
            },
            HeldFacts {
                model: other,
                ..held(2)
            },
        ] {
            assert!(matches!(
                next_step(ReportAnswer::Repriced(facts), &bound(2).await),
                Step::Reprice(_)
            ));
        }
    }

    /// Nothing a price can mend, whether or not the prices name a version.
    #[tokio::test]
    async fn a_report_priced_as_its_run_is_stops_at_the_known_lines() {
        for priced in [Some(2), None] {
            assert!(matches!(
                next_step(ReportAnswer::Repriced(held(2)), &bound(priced).await),
                Step::KnownRequestsOnly
            ));
        }
    }

    #[tokio::test]
    async fn a_moved_fence_stops_at_the_known_lines() {
        assert!(matches!(
            next_step(ReportAnswer::Fenced, &bound(2).await),
            Step::KnownRequestsOnly
        ));
    }
}
