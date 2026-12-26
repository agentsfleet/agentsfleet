//! The runner's schedules verb: a fleet keeping its own follow-ups on the
//! daemon's schedule plane, through the run it runs under.
//!
//! The fleet is never named here. It is the run's, proved by the daemon from
//! the path's `run_id`, so a body cannot reach another fleet's schedules. A
//! read and a delete carry the fence in the query; a create, an edit and a run
//! carry it in the body. The views a reply carries are the tenant surface's
//! own `afd_api_wire::schedule::View`, so a person and a fleet read one shape.
//! A create, an edit and a run name their call's item, so a retried request
//! answers the first result and changes nothing again.

use std::borrow::Cow;

use af_validate::nul_free;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// `POST /v1/runners/me/runs/{run_id}/schedules` request.
//
// The three text fields are bounded by `afd_cron::validate::Fields` at the
// daemon, the one place a schedule's grammar is decided, as the tenant create
// is.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleCreateRequest<'a> {
    /// The run's fencing token; a holder the fleet has superseded is refused.
    pub fencing_token: u64,
    /// The item this call is: a `UUIDv7` the runner mints once per call.
    /// A retry sends it again and gets the first result.
    #[serde(borrow)]
    pub item_id: Cow<'a, str>,
    /// The call's number within its run, from 1, as its record names it.
    pub call_number: u64,
    /// A five-field cron expression.
    #[serde(borrow)]
    pub cron: Cow<'a, str>,
    /// The zone the expression is read in; UTC when absent.
    #[serde(borrow, default)]
    pub timezone: Option<Cow<'a, str>>,
    /// What the fleet is asked to do when it fires.
    #[serde(borrow)]
    pub message: Cow<'a, str>,
    /// Whether it retires after its first fire.
    #[serde(default)]
    pub once: bool,
}

/// Changes to a fleet-created schedule. The attempt number is required; omitted schedule
/// fields keep their current values.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulePatchRequest<'a> {
    /// The run's fencing token; a holder the fleet has superseded is refused.
    pub fencing_token: u64,
    /// The item this call is: a `UUIDv7` the runner mints once per call.
    /// A retry sends it again and gets the first result.
    #[serde(borrow)]
    pub item_id: Cow<'a, str>,
    /// The call's number within its run, from 1, as its record names it.
    pub call_number: u64,
    /// A new expression.
    #[serde(borrow, default)]
    pub cron: Option<Cow<'a, str>>,
    /// A new zone.
    #[serde(borrow, default)]
    pub timezone: Option<Cow<'a, str>>,
    /// A new message.
    #[serde(borrow, default)]
    pub message: Option<Cow<'a, str>>,
    /// Whether it should stop firing.
    #[serde(default)]
    pub paused: Option<bool>,
}

/// `POST /v1/runners/me/runs/{run_id}/schedules/{schedule_id}/runs`
/// request: run the schedule now.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleRunRequest<'a> {
    /// The run's fencing token; a holder the fleet has superseded is refused.
    pub fencing_token: u64,
    /// The item this call is: a `UUIDv7` the runner mints once per call.
    /// A retry sends it again and gets the first result.
    #[serde(borrow)]
    pub item_id: Cow<'a, str>,
    /// The call's number within its run, from 1, as its record names it.
    pub call_number: u64,
}

/// What running a schedule now admitted.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRun<'a> {
    /// The event that is the new run.
    #[serde(borrow)]
    pub turn_id: Cow<'a, str>,
}

/// The query parameter that carries the run's fencing token.
///
/// A schedules read, a delete and a runs read carry no body, so the fence
/// rides the query; the page parameters beside it on a runs read are the
/// keyset pair every list takes (`af_core::paging`).
pub const QUERY_FENCING_TOKEN: &str = "fencing_token";

/// Early-cancel condition for one-shot timers.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerCancelCondition {
    /// Never cancel early when incoming messages arrive.
    #[default]
    Never,
    /// Cancel atomically when any incoming message arrives on the thread.
    Any,
    /// Cancel atomically when a message carrying `cancel_sender_id` arrives.
    Sender,
}

/// `POST /v1/runners/me/runs/{run_id}/timers` request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct TimerCreateRequest<'a> {
    /// The run's fencing token; a holder the fleet has superseded is refused.
    #[garde(skip)]
    pub fencing_token: u64,
    /// The item this call is: a `UUIDv7` the runner mints once per call.
    #[serde(borrow)]
    #[garde(skip)]
    pub item_id: Cow<'a, str>,
    /// The call's number within its run, from 1.
    #[garde(skip)]
    pub call_number: u64,
    /// Prompt delivered to the fleet when the timer fires.
    //
    // Its length is bounded with the schedules' texts, by
    // `afd_cron::validate::Fields` at the daemon, under the refusal they share.
    #[cfg_attr(
        feature = "openapi",
        schema(min_length = 1, max_length = 1_048_576, pattern = "\\S")
    )]
    #[serde(borrow)]
    #[garde(custom(nonblank), custom(nul_free))]
    pub prompt: Cow<'a, str>,
    /// One-shot timer delay in seconds (mutually exclusive with `cron_expression`).
    #[cfg_attr(feature = "openapi", schema(minimum = 1))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(range(min = 1)))]
    pub duration_seconds: Option<u64>,
    /// Early-cancel condition for one-shot timers (`never`, `any`, or `sender`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub timer_condition: Option<TimerCancelCondition>,
    /// Required `UUIDv7` sender id when `timer_condition` is `sender`.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub cancel_sender_id: Option<Cow<'a, str>>,
    /// Five-field cron expression (mutually exclusive with `duration_seconds`).
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub cron_expression: Option<Cow<'a, str>>,
    /// IANA timezone for `cron_expression`; defaults to `UTC`.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub timezone: Option<Cow<'a, str>>,
    /// Disable deterministic Blake3 jitter for recurring crons.
    #[serde(default)]
    #[garde(skip)]
    pub exact_timing: bool,
    /// Optional maximum recurring fire count before the cron retires.
    #[cfg_attr(feature = "openapi", schema(minimum = 1))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(range(min = 1)))]
    pub max_iterations: Option<u32>,
    /// Keep the recurring timer alive after its owning task completes.
    #[serde(default)]
    #[garde(skip)]
    pub daemon: bool,
}

/// Refuses a prompt that would wake the fleet with nothing to do.
fn nonblank<C: ?Sized>(value: &str, _: &C) -> garde::Result {
    if value.trim().is_empty() {
        return Err(garde::Error::new("prompt must hold text"));
    }
    Ok(())
}

/// `201 Created` body answered by `POST /v1/runners/me/runs/{run_id}/timers`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerCreated<'a> {
    /// Identifier of the created timer (`UUIDv7`).
    #[serde(borrow)]
    pub timer_id: Cow<'a, str>,
    /// First scheduled fire instant.
    #[serde(with = "crate::instant")]
    pub fire_at: jiff::Timestamp,
}

/// One active timer row returned by `GET /v1/runners/me/runs/{run_id}/timers`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerSummary<'a> {
    /// Timer identifier (`UUIDv7`).
    #[serde(borrow)]
    pub timer_id: Cow<'a, str>,
    /// Timer kind (`one_shot` or `cron`).
    #[serde(borrow)]
    pub timer_type: Cow<'a, str>,
    /// Prompt delivered when the timer fires.
    #[serde(borrow)]
    pub prompt: Cow<'a, str>,
    /// Next scheduled fire instant.
    #[serde(with = "crate::instant")]
    pub fire_at: jiff::Timestamp,
    /// Early-cancel condition (`never`, `any`, or `sender`).
    pub cancel_condition: TimerCancelCondition,
    /// Matched sender identifier when `cancel_condition` is `sender`.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub cancel_sender_id: Option<Cow<'a, str>>,
    /// Cron expression for recurring timers.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub cron_expression: Option<Cow<'a, str>>,
    /// IANA timezone for recurring timers.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<Cow<'a, str>>,
    /// Whether deterministic jitter is disabled.
    pub exact_timing: bool,
    /// Maximum recurring fires before retirement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u32>,
    /// Completed fire count.
    pub fired_count: u32,
    /// Whether the timer stays active after the owning task ends.
    pub daemon: bool,
    /// Creation instant.
    #[serde(with = "crate::instant")]
    pub created_at: jiff::Timestamp,
}

/// One page answered by `GET /v1/runners/me/runs/{run_id}/timers`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerListResponse<'a> {
    /// The active timers on this page, the next to fire first.
    #[serde(borrow)]
    pub items: Vec<TimerSummary<'a>>,
    /// Unknown without a separate count; always null.
    pub total: Option<u64>,
    /// Pass back as `starting_after` for the next page; null on the last one.
    #[serde(borrow)]
    pub next_cursor: Option<Cow<'a, str>>,
}

#[cfg(test)]
mod tests;
