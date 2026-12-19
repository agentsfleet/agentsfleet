//! An edit names the schedule's own fields, and at least one of them.

use crate::{DesiredStatus, Result, Schedule, error::ErrorKind, validate};
use afd_api_wire::schedule::{Patch, Status};

/// The schedule's intent once an edit is applied, every field validated.
pub(super) struct Replacement {
    pub(super) cron: String,
    pub(super) timezone: String,
    pub(super) message: String,
    pub(super) status: Status,
    pub(super) exact_timing: bool,
    pub(super) max_iterations: Option<i32>,
    pub(super) daemon: bool,
}

/// Applies `patch` over `row` and validates the merged fields.
pub(super) fn replacement(row: &Schedule, patch: &Patch) -> Result<Replacement> {
    let named = patch.cron.is_some()
        || patch.timezone.is_some()
        || patch.message.is_some()
        || patch.status.is_some()
        || patch.exact_timing.is_some()
        || patch.max_iterations.is_some()
        || patch.daemon.is_some();
    if !named {
        return Err(ErrorKind::Patch.into());
    }
    let current = if row.desired_status == DesiredStatus::Paused {
        Status::Paused
    } else {
        Status::Active
    };
    let replaced = Replacement {
        cron: patch.cron.clone().unwrap_or_else(|| row.cron.clone()),
        timezone: patch
            .timezone
            .clone()
            .unwrap_or_else(|| row.timezone.clone()),
        message: patch.message.clone().unwrap_or_else(|| row.message.clone()),
        status: patch.status.unwrap_or(current),
        exact_timing: patch.exact_timing.unwrap_or(row.exact_timing),
        max_iterations: patch.max_iterations.or(row.max_iterations),
        daemon: patch.daemon.unwrap_or(row.daemon),
    };
    validate::max_iterations(replaced.max_iterations)
        .map_err(|invalid| ErrorKind::Invalid { invalid })?;
    validate::Fields {
        expression: Some(&replaced.cron),
        timezone: Some(&replaced.timezone),
        message: Some(&replaced.message),
    }
    .check()
    .map_err(|invalid| ErrorKind::Invalid { invalid })?;
    Ok(replaced)
}
