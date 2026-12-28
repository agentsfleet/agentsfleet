//! The one report statement: its binder, in `$n` order beside the
//! text it orders, and the row it answers.

use af_core::id::Uuid7;
use afd_billing::price::RatedLine;
use afd_turns::view::Closed;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::{FromRow as _, postgres::PgRow};

use crate::error::{Result, query};
use crate::run::report::RunTokens;

/// Every write a terminal report makes, in one statement.
pub const COMMIT_REPORT: &str = include_str!("commit_report.sql");

/// The notice a durable task's settlement puts in the run's answer's place.
pub const APPLY_REPORT_NOTICE: &str = include_str!("apply_report_notice.sql");

/// What a query failure names the statement as.
const CONTEXT: &str = "one-statement report";

/// Logged when a settled run's token sums do not fit, and its metrics record
/// none.
const EVENT_RUN_TOKENS_UNREAD: &str = "report_run_tokens_unread";

/// The writes one report commits, bound in [`COMMIT_REPORT`]'s `$n` order.
#[derive(Debug)]
pub(crate) struct ReportStatement<'a> {
    pub(crate) run_id: &'a Uuid7,
    pub(crate) runner_id: &'a Uuid7,
    pub(crate) fleet_id: &'a Uuid7,
    pub(crate) workspace_id: &'a Uuid7,
    /// Whether a person stopped the run: it settles `stopped`, not `reported`.
    pub(crate) stopped: bool,
    /// The pricing facts the lines were priced under, which the statement
    /// guards on.
    pub(crate) posture: &'a str,
    pub(crate) provider: &'a str,
    pub(crate) model: &'a str,
    pub(crate) catalogue_version: Option<i64>,
    /// The runner's request lines, priced, and the id each is written under.
    pub(crate) lines: &'a [RatedLine],
    pub(crate) line_ids: &'a [Uuid7],
    /// The runtime line's tier and id; the statement measures and prices it.
    pub(crate) runtime_price: Option<Uuid7>,
    pub(crate) runtime_line_id: &'a Uuid7,
    pub(crate) status: &'a str,
    pub(crate) response_text: &'a str,
    pub(crate) tokens: i64,
    pub(crate) wall_ms: i64,
    pub(crate) failure_reason: Option<String>,
    pub(crate) failure_detail: Option<&'a str>,
    pub(crate) effort_fallback: Option<af_wire::reasoning::EffortFallback>,
    pub(crate) tool_calls: Option<&'a str>,
    pub(crate) parked_until: Option<Timestamp>,
    pub(crate) sandbox_idle_park: std::time::Duration,
    pub(crate) host_digest: Option<&'a str>,
    pub(crate) host_connection: Option<&'a Uuid7>,
    pub(crate) delivery_id: &'a Uuid7,
    pub(crate) delivery_receipt: &'a Uuid7,
    /// What the event's thread is owed when a failed run wrote no answer; a
    /// clean run carries none, so its silence stays silence.
    pub(crate) unanswered_notice: Option<&'a str>,
}

/// [`COMMIT_REPORT`] while its parameters are being bound.
type Statement<'q> = sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>;

impl<'a> ReportStatement<'a> {
    /// Runs the statement and reads its one row.
    pub(crate) async fn run(&self, connection: &mut sqlx::PgConnection) -> Result<ReportAnswer> {
        let head = sqlx::query(COMMIT_REPORT)
            .bind(self.run_id)
            .bind(self.runner_id)
            .bind(afd_billing::nanos::MS_PER_SEC)
            .bind(crate::run::sql::RUN_STATUS_ACTIVE)
            .bind(settled_status(self.stopped))
            .bind(af_wire::usage::LineKind::Model.as_str())
            .bind(afd_billing::RUN_NANOS_PER_SEC)
            .bind(self.runtime_price.as_ref())
            .bind(self.posture)
            .bind(self.provider)
            .bind(self.model)
            .bind(self.catalogue_version);
        let row = self
            .bind_lines(head)
            .bind(self.runtime_line_id)
            .bind(self.status)
            .bind(self.response_text)
            .bind(self.tokens)
            .bind(self.wall_ms)
            .bind(self.failure_reason.as_deref())
            .bind(self.failure_detail)
            .bind(self.tool_calls)
            .bind(af_core::turn::status::RECEIVED)
            .bind(afd_api_wire::approval::status::PENDING)
            .bind(self.parked_until.map(Timestamp::to_sqlx))
            .bind(self.sandbox_idle_park)
            .bind(self.delivery_id)
            .bind(self.delivery_receipt)
            .bind(
                afd_app::Provider::ALL
                    .iter()
                    .map(|provider| provider.id())
                    .collect::<Vec<_>>(),
            )
            .bind(self.fleet_id)
            .bind(self.workspace_id)
            .bind(i64::from(u32::MAX))
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::MAX)
            .bind(self.unanswered_notice)
            .bind(self.host_digest)
            .bind(self.host_connection)
            .bind(
                self.parked_until
                    .map(|_| afd_runner::capacity::renewable_states()),
            )
            .bind(af_core::turn::status::CANCELLED)
            .bind(af_core::lane::status::IDLE)
            .bind(af_core::lane::lane_type::CHAT)
            .bind(af_core::turn::status::WAITING)
            .bind(af_wire::turn::TurnKind::Continuation.as_str())
            .bind(self.effort_fallback.map(sqlx::types::Json))
            .fetch_one(connection)
            .await
            .map_err(query(CONTEXT))?;
        ReportAnswer::read(&row, self.run_id)
    }

    /// Binds `$13` to `$24`: the runner's request lines, as parallel arrays.
    fn bind_lines<'q>(&self, statement: Statement<'q>) -> Statement<'q>
    where
        'a: 'q,
    {
        let lines = self.lines;
        let column = |field: fn(&RatedLine) -> i64| lines.iter().map(field).collect::<Vec<i64>>();
        statement
            .bind(self.line_ids)
            .bind(column(|line| i64::from(line.usage.seq)))
            .bind(
                lines
                    .iter()
                    .map(|line| line.usage.at.to_sqlx())
                    .collect::<Vec<_>>(),
            )
            .bind(column(|line| i64::from(line.usage.input_tokens)))
            .bind(column(|line| i64::from(line.usage.cached_input_tokens)))
            .bind(column(|line| i64::from(line.usage.cache_write_tokens)))
            .bind(column(|line| i64::from(line.usage.cache_write_5m_tokens)))
            .bind(column(|line| i64::from(line.usage.cache_write_1h_tokens)))
            .bind(column(|line| i64::from(line.usage.output_tokens)))
            .bind(
                lines
                    .iter()
                    .map(|line| line.price.clone())
                    .collect::<Vec<_>>(),
            )
            .bind(column(|line| {
                i64::try_from(line.unpriced_tokens).unwrap_or(i64::MAX)
            }))
            .bind(column(|line| line.charged.as_i64()))
    }
}

/// [`COMMIT_REPORT`]'s row, before the closing event is read from it.
#[derive(Debug, sqlx::FromRow)]
struct AnswerRow {
    moved_runs: i64,
    accepted_park: Option<jiff_sqlx::Timestamp>,
    run_status: Option<String>,
    held_posture: Option<String>,
    held_provider: Option<String>,
    held_model: Option<String>,
    catalogue_version: i64,
    fence_holds: Option<bool>,
    has_durable_task: Option<bool>,
    has_checkpoint_head: Option<bool>,
    reply_provider: Option<String>,
    turn_request_json: Option<String>,
    memory_publishes_workspace: bool,
    owed_id: Option<Uuid7>,
    resolved_tool_calls: Option<String>,
    input_tokens: Option<i64>,
    cached_input_tokens: Option<i64>,
    cache_write_tokens: Option<i64>,
    output_tokens: Option<i64>,
    charged_nanos: i64,
    model_nanos: i64,
    turn_id: Option<Uuid7>,
}

/// What the report statement answered.
#[derive(Debug)]
pub(crate) enum ReportAnswer {
    /// This report settled the run, and every write landed.
    Settled(Box<SettledReport>),
    /// This runner settled the run before; nothing was written.
    AlreadySettled,
    /// The run's fence moved; nothing was written.
    Fenced,
    /// The run is live under pricing facts other than the ones bound;
    /// nothing was written, and these are its own.
    Repriced(HeldFacts),
}

/// A settled report's answers.
#[derive(Debug)]
pub(crate) struct SettledReport {
    pub(crate) accepted_park: Option<Timestamp>,
    /// Whether the run runs a durable task, whose usage and settlement
    /// follow in the same transaction.
    pub(crate) has_durable_task: bool,
    /// Whether this turn owns a row in `runner.checkpoint_heads`.
    pub(crate) has_checkpoint_head: bool,
    pub(crate) closed: Option<Closed>,
    pub(crate) owed: Option<Uuid7>,
    pub(crate) reply_provider: Option<String>,
    pub(crate) turn_request_json: Option<String>,
    pub(crate) memory_publishes_workspace: bool,
    pub(crate) resolved_tool_calls: Option<String>,
    pub(crate) tokens: RunTokens,
    pub(crate) charged: afd_billing::Nanos,
    pub(crate) model_nanos: afd_billing::Nanos,
}

/// The pricing facts a live run holds, for the caller to price it again under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldFacts {
    pub(crate) posture: String,
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) catalogue_version: i64,
}

impl ReportAnswer {
    fn read(row: &PgRow, run_id: &Uuid7) -> Result<Self> {
        let answer = AnswerRow::from_row(row).map_err(query(CONTEXT))?;
        if answer.moved_runs == 0 {
            return Ok(Self::unwritten(answer));
        }
        let closed = match answer.turn_id {
            Some(_) => Some(Closed::read(row)?),
            None => None,
        };
        let tokens = tokens_of(&answer, run_id);
        Ok(Self::Settled(Box::new(SettledReport {
            accepted_park: answer.accepted_park.map(Into::into),
            has_durable_task: answer.has_durable_task.unwrap_or(false),
            has_checkpoint_head: answer.has_checkpoint_head.unwrap_or(false),
            closed,
            owed: answer.owed_id,
            reply_provider: answer.reply_provider,
            turn_request_json: answer.turn_request_json,
            memory_publishes_workspace: answer.memory_publishes_workspace,
            resolved_tool_calls: answer.resolved_tool_calls,
            tokens,
            charged: afd_billing::Nanos::from_i64(answer.charged_nanos),
            model_nanos: afd_billing::Nanos::from_i64(answer.model_nanos),
        })))
    }

    /// Why nothing was written: settled before, fenced, or priced wrongly.
    fn unwritten(answer: AnswerRow) -> Self {
        if answer.run_status.as_deref().is_some_and(is_settled) {
            return Self::AlreadySettled;
        }
        match (
            answer.fence_holds,
            answer.held_posture,
            answer.held_provider,
            answer.held_model,
        ) {
            (Some(true), Some(posture), Some(provider), Some(model)) => Self::Repriced(HeldFacts {
                posture,
                provider,
                model,
                catalogue_version: answer.catalogue_version,
            }),
            _ => Self::Fenced,
        }
    }
}

/// The status a report settles its run in: `stopped` for a run a person
/// stopped, `reported` for every other.
pub(crate) const fn settled_status(stopped: bool) -> &'static str {
    if stopped {
        crate::run::sql::RUN_STATUS_STOPPED
    } else {
        crate::run::sql::RUN_STATUS_REPORTED
    }
}

/// Whether `status` is one a report settles a run in, so a replayed report
/// finds its own earlier copy's work.
pub(crate) fn is_settled(status: &str) -> bool {
    status == crate::run::sql::RUN_STATUS_REPORTED || status == crate::run::sql::RUN_STATUS_STOPPED
}

/// The run's token sums, or none, logged, when a sum does not fit: the
/// report's money has settled, so its metrics are what gives way.
fn tokens_of(answer: &AnswerRow, run_id: &Uuid7) -> RunTokens {
    if let (
        Some(input_tokens),
        Some(cached_input_tokens),
        Some(cache_write_tokens),
        Some(output_tokens),
    ) = (
        answer.input_tokens,
        answer.cached_input_tokens,
        answer.cache_write_tokens,
        answer.output_tokens,
    ) {
        return RunTokens {
            input_tokens,
            cached_input_tokens,
            cache_write_tokens,
            output_tokens,
        };
    }
    let run_id = run_id.as_str();
    let error_code = af_core::error_code::INTERNAL_DB_QUERY.as_str();
    {
        let (reason, event, message) = (
            &"a token sum does not fit in a signed 64-bit count",
            &EVENT_RUN_TOKENS_UNREAD,
            format_args!("a settled run's tokens could not be summed; its metrics record none"),
        );
        tracing::warn!(message, error_code, run_id, reason, event);
    };
    RunTokens::default()
}
