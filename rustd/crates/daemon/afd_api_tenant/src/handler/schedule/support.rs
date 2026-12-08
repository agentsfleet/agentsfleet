//! The shapes a caller sends.

use serde::Deserialize;

/// The two segments beyond the workspace that an item template carries.
#[derive(Debug, Deserialize)]
pub(crate) struct SchedulePath {
    /// The fleet named in the path, still text.
    pub(crate) fleet_id: String,
    /// The schedule named in the path, still text.
    pub(crate) schedule_id: String,
}

/// What a caller sends to create a schedule.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "openapi", schema(as = ScheduleWrite))]
#[derive(Debug, Deserialize)]
pub(super) struct Create {
    /// The expression it fires on.
    pub(super) cron: String,
    /// The zone that expression is read in. Absent means UTC.
    pub(super) timezone: Option<String>,
    /// What the fleet is asked to do when it fires.
    pub(super) message: String,
    /// When `true`, fires at the exact cron boundary without jitter. Default `false`.
    #[serde(default)]
    pub(super) exact_timing: bool,
    /// Optional positive cap on fires before the schedule exhausts.
    #[serde(default)]
    pub(super) max_iterations: Option<i32>,
    /// When `true` (default), survives durable-task completion.
    #[serde(default = "default_daemon")]
    pub(super) daemon: bool,
}

const fn default_daemon() -> bool {
    true
}
