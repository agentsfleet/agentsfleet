//! How a fleet's schedules are rendered to the people who own them.
//!
//! The dashboard and the CLI both read this surface, which is why the shape
//! lives here rather than beside the handler that fills it.

use std::borrow::Cow;

use serde::Serialize;

/// One schedule, as the tenant surface renders it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize)]
pub struct View<'s> {
    /// Its identity.
    #[serde(borrow)]
    pub schedule_id: Cow<'s, str>,
    /// The fleet it wakes.
    #[serde(borrow)]
    pub fleet_id: Cow<'s, str>,
    /// The expression it fires on.
    #[serde(borrow)]
    pub cron: Cow<'s, str>,
    /// The zone that expression is read in.
    #[serde(borrow)]
    pub timezone: Cow<'s, str>,
    /// What the fleet is asked to do.
    #[serde(borrow)]
    pub message: Cow<'s, str>,
    /// Who made it: `api` for a person, `fleet` for the fleet while it ran.
    /// Only a `fleet` schedule can be changed by the fleet.
    #[serde(borrow)]
    pub source: Cow<'s, str>,
    /// Whether it retires after its first fire.
    pub once: bool,
    /// When true, fires on the exact cron boundary without jitter.
    pub exact_timing: bool,
    /// Optional cap on total recurring fires before stopping automatically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<i32>,
    /// Whether this schedule outlives its owning durable task.
    pub daemon: bool,
    /// What the operator wants it to be doing.
    #[serde(borrow)]
    pub status: Cow<'s, str>,
    /// The schedule's current `ETag`; send it in `If-Match` to change it.
    pub etag: String,
    /// The expression in words, with the zone it is read in, for example
    /// `At 9:00 AM (Asia/Kolkata)`.
    pub description: String,
    /// Whether the schedule will run, as the server reads it now.
    pub run_state: RunState,
    /// When it next runs, computed by the server from the expression and its
    /// zone. Null unless `run_state` is `scheduled`.
    #[serde(with = "af_wire::instant::option")]
    pub next_run_at: Option<jiff::Timestamp>,
    /// When it was created.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
    /// When it was last changed.
    #[serde(with = "af_wire::instant")]
    pub updated_at: jiff::Timestamp,
}

/// Whether a schedule will run, so a client never computes a run time for one
/// that is paused or unreadable.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Active; `next_run_at` names the next run.
    Scheduled,
    /// Stored without firing until it is resumed.
    Paused,
    /// It will not run on its own: a one-off's instant has passed or its
    /// expression has no future match.
    NextRunUnavailable,
}

/// A page of schedules.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize)]
pub struct Page<'s> {
    /// The fleet's schedules, oldest first.
    #[serde(borrow)]
    pub schedules: Vec<View<'s>>,
}
