//! Runner-emitted background process lifecycle frames (`process_started`,
//! `process_exited`) forwarded over the native activity stream to the fleet tail.

use std::borrow::Cow;

use af_validate::TEXT_MAX_CHARS;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// A background command auto-backgrounded inside the guest sandbox.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ProcessStarted<'a> {
    /// Guest process identifier returned by `run_command`.
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub process_id: Cow<'a, str>,
    /// Owning conversation or subagent lane identifier.
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub parent_lane_id: Cow<'a, str>,
    /// Secret-scrubbed command summary for operator display.
    #[serde(borrow)]
    #[garde(length(chars, max = TEXT_MAX_CHARS))]
    pub command: Cow<'a, str>,
    /// True when started with `daemon = true`.
    #[garde(skip)]
    pub daemon: bool,
    /// Owning lane role label (`"root"` or subagent role).
    #[serde(borrow)]
    #[garde(length(chars, max = TEXT_MAX_CHARS))]
    pub role: Cow<'a, str>,
    /// Workspace isolation mode (`"root"`, `"inherit"`, `"share"`, or `"branch"`).
    #[serde(borrow)]
    #[garde(length(chars, max = TEXT_MAX_CHARS))]
    pub workspace_mode: Cow<'a, str>,
    /// Current process status (`"running"`).
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub status: Cow<'a, str>,
}

/// A background guest process terminated (`exited`, `killed`, or `migrated`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ProcessExited<'a> {
    /// Guest process identifier.
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub process_id: Cow<'a, str>,
    /// Owning conversation or subagent lane identifier.
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub parent_lane_id: Cow<'a, str>,
    /// Process exit code when it exited normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub exit_code: Option<i32>,
    /// Lifecycle termination kind (`"exited"`, `"killed"`, or `"migrated"`).
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub exit_kind: Cow<'a, str>,
    /// Elapsed runtime in milliseconds.
    #[garde(skip)]
    pub elapsed_ms: u64,
    /// True when the process was started with `daemon = true`.
    #[garde(skip)]
    pub daemon: bool,
    /// Owning lane role label.
    #[serde(borrow)]
    #[garde(length(chars, max = TEXT_MAX_CHARS))]
    pub role: Cow<'a, str>,
    /// Workspace isolation mode.
    #[serde(borrow)]
    #[garde(length(chars, max = TEXT_MAX_CHARS))]
    pub workspace_mode: Cow<'a, str>,
    /// Terminal process status (`"exited"`, `"killed"`, or `"migrated"`).
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub status: Cow<'a, str>,
}
