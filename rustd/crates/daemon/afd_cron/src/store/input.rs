//! Schedule intent and fire-target values shared by the store operations.

use crate::model::{DesiredStatus, Source};
use af_core::id::Uuid7;

/// What a schedule is created from.
#[derive(Debug, Clone, Copy)]
pub struct NewSchedule<'a> {
    /// The fleet the schedule wakes.
    pub fleet: &'a Uuid7,
    /// Who asked for it.
    pub source: Source,
    /// The expression, already through [`crate::validate::cron`].
    pub cron: &'a str,
    /// The zone, already through [`crate::validate::timezone`].
    pub timezone: &'a str,
    /// The message, already through [`crate::validate::message`].
    pub message: &'a str,
    /// Whether it retires after its first fire.
    pub once: bool,
    /// Opts out of Blake3 jitter when true.
    pub exact_timing: bool,
    /// Optional cap on total recurring fires before stopping automatically.
    pub max_iterations: Option<i32>,
    /// Whether this schedule outlives its owning durable task.
    pub daemon: bool,
}

/// What an edit changes, field by field.
#[derive(Debug, Clone, Copy, Default)]
pub struct Change<'a> {
    /// A new expression, or the one already stored.
    pub cron: Option<&'a str>,
    /// A new zone, or the one already stored.
    pub timezone: Option<&'a str>,
    /// A new message, or the one already stored.
    pub message: Option<&'a str>,
    /// A new intent, or the one already stored.
    pub desired_status: Option<DesiredStatus>,
    /// A new exact-timing flag, or the one already stored.
    pub exact_timing: Option<bool>,
    /// A new max-iterations cap, or the one already stored.
    pub max_iterations: Option<i32>,
    /// A new daemon flag, or the one already stored.
    pub daemon: Option<bool>,
}

/// Where a manual run-now fire is going.
#[derive(Debug, Clone)]
pub struct FireTarget {
    /// Known active fire instant from `thread.timers`, when armed.
    pub scheduled_at: Option<jiff::Timestamp>,
    /// The fleet to wake.
    pub fleet: Uuid7,
    /// The workspace the event is stamped with.
    pub workspace: Uuid7,
    /// What the fleet is asked to do.
    pub message: String,
    /// Human description resolved from the same stored schedule as the message.
    pub description: String,
    /// Whether the schedule retires once this fire is admitted.
    pub once: bool,
    /// What the operator wants this schedule to be doing.
    pub desired_status: DesiredStatus,
    /// What the fleet's own row says it is doing.
    pub fleet_status: String,
}
