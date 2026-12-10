//! Typed domain model for `thread.timers` rows and dispatcher claims.

use std::time::Duration;

use af_core::id::Uuid7;
use af_core::timer::{cancel_condition, timer_type};
use af_observability::metrics::label::scheduler::TimerType as MetricTimerType;
use jiff::Timestamp;

use crate::error::{Result, row_unreadable};

/// Closed set of `thread.timers.timer_type` values (`STS`: validated in Rust, never SQL `CHECK`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimerType {
    /// Agent or user one-shot sleep timer.
    OneShot,
    /// Native recurring cron schedule backed by `fleet.schedules`.
    Cron,
    /// Out-of-transaction durable-task external wait recheck.
    WaitRecheck,
    /// Multi-replica runner lease expiry reaper.
    LeaseReaper,
    /// Periodic expired durable-task sweeper.
    ExpiredTaskSweep,
    /// Periodic expired approval-gate sweeper.
    ApprovalSweep,
    /// Exponential backoff retry after transient `HeadRefresh::Unavailable`.
    HeadRefreshRetry,
}

impl TimerType {
    /// Stored database spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneShot => timer_type::ONE_SHOT,
            Self::Cron => timer_type::CRON,
            Self::WaitRecheck => timer_type::WAIT_RECHECK,
            Self::LeaseReaper => timer_type::LEASE_REAPER,
            Self::ExpiredTaskSweep => timer_type::EXPIRED_TASK_SWEEP,
            Self::ApprovalSweep => timer_type::APPROVAL_SWEEP,
            Self::HeadRefreshRetry => timer_type::HEAD_REFRESH_RETRY,
        }
    }

    /// Parses a stored database spelling.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            timer_type::ONE_SHOT => Some(Self::OneShot),
            timer_type::CRON => Some(Self::Cron),
            timer_type::WAIT_RECHECK => Some(Self::WaitRecheck),
            timer_type::LEASE_REAPER => Some(Self::LeaseReaper),
            timer_type::EXPIRED_TASK_SWEEP => Some(Self::ExpiredTaskSweep),
            timer_type::APPROVAL_SWEEP => Some(Self::ApprovalSweep),
            timer_type::HEAD_REFRESH_RETRY => Some(Self::HeadRefreshRetry),
            _ => None,
        }
    }

    /// Matching OpenTelemetry metric label variant.
    #[must_use]
    pub const fn metric_label(self) -> MetricTimerType {
        match self {
            Self::OneShot => MetricTimerType::OneShot,
            Self::Cron => MetricTimerType::Cron,
            Self::WaitRecheck => MetricTimerType::WaitRecheck,
            Self::LeaseReaper => MetricTimerType::LeaseReaper,
            Self::ExpiredTaskSweep => MetricTimerType::ExpiredTaskSweep,
            Self::ApprovalSweep => MetricTimerType::ApprovalSweep,
            Self::HeadRefreshRetry => MetricTimerType::HeadRefreshRetry,
        }
    }

    /// Periodic lease interval for recurring cluster system timers; `None` for non-periodic types.
    #[must_use]
    pub const fn system_lease_interval(self) -> Option<Duration> {
        match self {
            Self::LeaseReaper => Some(Duration::from_secs(5)),
            Self::WaitRecheck | Self::ExpiredTaskSweep | Self::ApprovalSweep => {
                Some(Duration::from_secs(30))
            }
            Self::OneShot | Self::Cron | Self::HeadRefreshRetry => None,
        }
    }

    /// User-visible timer types returned in fleet timer listings.
    pub const USER_VISIBLE: &'static [&'static str] = &[timer_type::ONE_SHOT, timer_type::CRON];
}

/// Closed set of `thread.timers.cancel_condition` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CancelCondition {
    /// Never cancels early when incoming turns arrive.
    Never,
    /// Cancels atomically when any new turn arrives on the thread.
    Any,
    /// Cancels atomically when a turn arrives with matching `cancel_sender_id`.
    Sender,
}

impl CancelCondition {
    /// Stored database spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Never => cancel_condition::NEVER,
            Self::Any => cancel_condition::ANY,
            Self::Sender => cancel_condition::SENDER,
        }
    }

    /// Parses a stored database spelling.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            cancel_condition::NEVER => Some(Self::Never),
            cancel_condition::ANY => Some(Self::Any),
            cancel_condition::SENDER => Some(Self::Sender),
            _ => None,
        }
    }
}

/// Persisted `thread.timers` row decoded into typed Rust values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timer {
    /// Primary identifier (`UUIDv7`).
    pub id: Uuid7,
    /// Owning workspace, or `None` for cluster-wide system timers.
    pub workspace_id: Option<Uuid7>,
    /// Owning fleet, or `None` for cluster-wide system timers.
    pub fleet_id: Option<Uuid7>,
    /// Owning thread, or `None` for cluster-wide system timers.
    pub thread_id: Option<Uuid7>,
    /// Owning `fleet.schedules` row when `timer_type == TimerType::Cron`.
    pub schedule_id: Option<Uuid7>,
    /// Optional owning `fleet.durable_tasks` row for task-scoped cancellation.
    pub durable_task_id: Option<Uuid7>,
    /// Kind of timer.
    pub timer_type: TimerType,
    /// Prompt delivered when the timer fires.
    pub prompt: String,
    /// Next scheduled fire instant.
    pub fire_at: Timestamp,
    /// Early-cancel rule evaluated during turn admission.
    pub cancel_condition: CancelCondition,
    /// Sender matched when `cancel_condition == CancelCondition::Sender`.
    pub cancel_sender_id: Option<Uuid7>,
    /// Optional 5-field cron expression for recurring timers.
    pub cron_expression: Option<String>,
    /// Optional IANA timezone for recurring timers.
    pub timezone: Option<String>,
    /// Whether deterministic jitter is disabled.
    pub exact_timing: bool,
    /// Maximum recurring fires before exhaustion; `None` means unbounded.
    pub max_iterations: Option<u32>,
    /// Completed fire count.
    pub fired_count: u32,
    /// Whether the timer survives task termination.
    pub daemon: bool,
    /// Run identifier that created this timer, if any.
    pub created_by_run_id: Option<Uuid7>,
    /// Instant the timer was cancelled, if any.
    pub cancelled_at: Option<Timestamp>,
    /// Instant the timer terminally fired or exhausted, if any.
    pub fired_at: Option<Timestamp>,
    /// Creation instant.
    pub created_at: Timestamp,
    /// Last update instant.
    pub updated_at: Timestamp,
}

/// Validated input for creating a new `thread.timers` row.
#[derive(Debug, Clone)]
pub struct NewTimer<'a> {
    /// Caller-supplied identifier (e.g. `item_id` for idempotent runner calls), or `None` to mint.
    pub id: Option<&'a Uuid7>,
    /// Owning workspace.
    pub workspace_id: Option<&'a Uuid7>,
    /// Owning fleet.
    pub fleet_id: Option<&'a Uuid7>,
    /// Owning thread.
    pub thread_id: Option<&'a Uuid7>,
    /// Optional parent `fleet.schedules` row.
    pub schedule_id: Option<&'a Uuid7>,
    /// Optional parent `fleet.durable_tasks` row.
    pub durable_task_id: Option<&'a Uuid7>,
    /// Kind of timer.
    pub timer_type: TimerType,
    /// Prompt delivered on fire.
    pub prompt: &'a str,
    /// Scheduled fire instant.
    pub fire_at: Timestamp,
    /// Early-cancel condition.
    pub cancel_condition: CancelCondition,
    /// Sender matched when `cancel_condition == CancelCondition::Sender`.
    pub cancel_sender_id: Option<&'a Uuid7>,
    /// Optional 5-field cron expression.
    pub cron_expression: Option<&'a str>,
    /// Optional IANA timezone.
    pub timezone: Option<&'a str>,
    /// Opt out of Blake3 jitter when `true`.
    pub exact_timing: bool,
    /// Optional maximum recurring fire count.
    pub max_iterations: Option<u32>,
    /// Survives owning task completion when `true`.
    pub daemon: bool,
    /// Optional creating run identifier.
    pub created_by_run_id: Option<&'a Uuid7>,
}

/// One timer row claimed by `TimerDispatcher` and handed to [`super::TimerHandler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedTimer {
    /// Timer identifier.
    pub id: Uuid7,
    /// Owning workspace, if scoped to a fleet.
    pub workspace_id: Option<Uuid7>,
    /// Owning fleet, if scoped to a fleet.
    pub fleet_id: Option<Uuid7>,
    /// Owning thread, if scoped to a thread.
    pub thread_id: Option<Uuid7>,
    /// Owning `fleet.schedules` row, if cron-backed.
    pub schedule_id: Option<Uuid7>,
    /// Optional owning durable task.
    pub durable_task_id: Option<Uuid7>,
    /// Timer kind.
    pub timer_type: TimerType,
    /// Prompt text to deliver.
    pub prompt: String,
    /// Scheduled fire instant prior to this claim.
    pub fire_at: Timestamp,
    /// PostgreSQL `statement_timestamp()` at claim time (`SQL-SWEEPCLOCK`).
    pub claimed_at: Timestamp,
    /// Whether this timer opted out of jitter.
    pub exact_timing: bool,
    /// Optional maximum recurring fires.
    pub max_iterations: Option<u32>,
    /// One-based fire sequence number after this claim (`old fired_count + 1`).
    pub fired_count: u32,
    /// Whether the timer survives task termination.
    pub daemon: bool,
    /// True when this claim reached `max_iterations` and retired the recurring timer.
    pub exhausted: bool,
}

#[derive(Debug, sqlx::FromRow)]
pub(super) struct TimerRow {
    pub(super) id: Uuid7,
    pub(super) workspace_id: Option<Uuid7>,
    pub(super) fleet_id: Option<Uuid7>,
    pub(super) thread_id: Option<Uuid7>,
    pub(super) schedule_id: Option<Uuid7>,
    pub(super) durable_task_id: Option<Uuid7>,
    pub(super) timer_type: String,
    pub(super) prompt: String,
    pub(super) fire_at: jiff_sqlx::Timestamp,
    pub(super) cancel_condition: String,
    pub(super) cancel_sender_id: Option<Uuid7>,
    pub(super) cron_expression: Option<String>,
    pub(super) timezone: Option<String>,
    pub(super) exact_timing: bool,
    pub(super) max_iterations: Option<i32>,
    pub(super) fired_count: i32,
    pub(super) daemon: bool,
    pub(super) created_by_run_id: Option<Uuid7>,
    pub(super) cancelled_at: Option<jiff_sqlx::Timestamp>,
    pub(super) fired_at: Option<jiff_sqlx::Timestamp>,
    pub(super) created_at: jiff_sqlx::Timestamp,
    pub(super) updated_at: jiff_sqlx::Timestamp,
}

impl TryFrom<TimerRow> for Timer {
    type Error = crate::Error;

    fn try_from(row: TimerRow) -> Result<Self> {
        let timer_type =
            TimerType::parse(&row.timer_type).ok_or_else(|| row_unreadable("timer_type"))?;
        let cancel_condition = CancelCondition::parse(&row.cancel_condition)
            .ok_or_else(|| row_unreadable("cancel_condition"))?;
        let max_iterations = row
            .max_iterations
            .map(|value| u32::try_from(value).map_err(|_range| row_unreadable("max_iterations")))
            .transpose()?;
        let fired_count =
            u32::try_from(row.fired_count).map_err(|_range| row_unreadable("fired_count"))?;
        Ok(Self {
            id: row.id,
            workspace_id: row.workspace_id,
            fleet_id: row.fleet_id,
            thread_id: row.thread_id,
            schedule_id: row.schedule_id,
            durable_task_id: row.durable_task_id,
            timer_type,
            prompt: row.prompt,
            fire_at: row.fire_at.to_jiff(),
            cancel_condition,
            cancel_sender_id: row.cancel_sender_id,
            cron_expression: row.cron_expression,
            timezone: row.timezone,
            exact_timing: row.exact_timing,
            max_iterations,
            fired_count,
            daemon: row.daemon,
            created_by_run_id: row.created_by_run_id,
            cancelled_at: row.cancelled_at.map(jiff_sqlx::Timestamp::to_jiff),
            fired_at: row.fired_at.map(jiff_sqlx::Timestamp::to_jiff),
            created_at: row.created_at.to_jiff(),
            updated_at: row.updated_at.to_jiff(),
        })
    }
}
