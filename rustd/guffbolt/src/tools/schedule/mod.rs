//! The unified `schedule` tool over the [`Scheduler`] backend: one-shot
//! sleep timers, recurring crons, listing, and cancellation.
//!
//! ```text
//!  schedule ─► Scheduler ─┬─► LocalScheduler: a file, read by `due`
//!                         └─► an embedder's durable timer service
//! ```
//!
//! A call parses its arguments and asks its scheduler; the scheduler answers
//! in its own words, which the model reads as they came: a service's JSON, or
//! the local scheduler's. A scheduler that acts outside the process derives
//! its idempotency key from the call's [`CallRef`], so a retried call creates
//! nothing twice. Nothing here keeps a clock: the scheduler fires a timer, and
//! the embedder runs what it fired.

mod local;
mod moment;
mod store;
pub mod tool;

use std::fmt;
use std::pin::Pin;

use crate::tools::Refusal;
use crate::transcript::CallRef;

pub use self::local::{Due, LocalScheduler};
pub use self::tool::{Schedule, ScheduleAction, ScheduleArguments, TimerCondition};

/// What a schedule call reads back when its scheduler answered with nothing,
/// such as a timer cancelled outright.
pub(super) const DONE: &str = "done";

/// One scheduler call's work: what the model reads back, or the refusal.
pub type ScheduleFuture<'a> = Pin<Box<dyn Future<Output = Result<String, Refusal>> + Send + 'a>>;

/// One timer or recurring cron to arm on a [`Scheduler`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimerRequest<'a> {
    /// The run whose call this is. A call is numbered within its run, so the
    /// two together say whether a request is a retry.
    pub run_id: &'a str,
    /// Prompt delivered when the timer fires.
    pub prompt: &'a str,
    /// Relative one-shot delay in seconds (mutually exclusive with `cron_expression`).
    pub duration_seconds: Option<u64>,
    /// Early-cancel condition (`never`, `any`, or `sender`).
    pub timer_condition: Option<TimerCondition>,
    /// Sender identifier required when `timer_condition` is `sender`.
    pub cancel_sender_id: Option<&'a str>,
    /// Five-field cron expression (mutually exclusive with `duration_seconds`).
    pub cron_expression: Option<&'a str>,
    /// IANA timezone for `cron_expression`; UTC when `None`.
    pub timezone: Option<&'a str>,
    /// Disable deterministic jitter on recurring crons.
    pub exact_timing: bool,
    /// Optional maximum recurring fire count before retirement.
    pub max_iterations: Option<u32>,
    /// Keep the recurring timer alive after the current task finishes.
    pub persistent: bool,
}

/// Where a run's timers and recurring crons are kept and fired.
///
/// Each method answers the text the model reads, in the scheduler's own words.
/// An empty answer reads `done`. Mutating methods take the call's [`CallRef`],
/// which a scheduler keys retries by.
pub trait Scheduler: Send + Sync + fmt::Debug {
    /// Arms a one-shot timer or recurring cron.
    fn create<'a>(&'a self, call: &'a CallRef, request: TimerRequest<'a>) -> ScheduleFuture<'a>;

    /// Lists active timers: the first page, or the one after `starting_after`,
    /// a cursor an earlier page named. A scheduler that answers every timer at
    /// once names no cursor.
    fn list<'a>(&'a self, starting_after: Option<&'a str>) -> ScheduleFuture<'a>;

    /// Cancels the timer named `timer_id`.
    fn cancel<'a>(&'a self, call: &'a CallRef, timer_id: &'a str) -> ScheduleFuture<'a>;
}

/// The call's output: the scheduler's answer, `done` for an empty one, or its
/// refusal.
pub(super) fn answered(reply: Result<String, Refusal>) -> crate::ToolOutput {
    match reply {
        Ok(text) if text.is_empty() => crate::ToolOutput::succeeded(DONE),
        Ok(text) => crate::ToolOutput::succeeded(text),
        Err(refusal) => refusal.into(),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod local_tests;
