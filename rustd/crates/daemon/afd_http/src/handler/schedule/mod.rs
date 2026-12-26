//! How a schedule write answers, for every plane that writes one.
//!
//! The tenant surface and the runner's schedules verb drive the same native
//! PostgreSQL store, so they answer the same outcomes the same way: a written
//! schedule renders its view with its current `ETag`, and a removed schedule
//! answers `204 No Content`.

use af_core::error_code;
use afd_cron::{Refused, Schedule, validate};
use axum::Json;
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::Refusal;

/// The refusal a fleet changing a schedule a person made earns.
pub const DETAIL_NOT_FLEET_OWNED: &str =
    "A fleet can change or delete only the schedules it created; a person created this one.";

/// A schedule's fields, bounded and read, or the refusal the first broken one
/// earns.
///
/// # Errors
/// `UZ-REQ-001` carrying the sentence of the first field that broke, or the
/// text ceiling's own refusal for a message past it.
pub fn checked(fields: validate::Fields<'_>) -> Result<(), Refusal> {
    fields.check().map_err(|invalid| match invalid {
        validate::Invalid::MessageTooLong => Refusal::input_too_long(),
        broken => Refusal::coded(error_code::INVALID_REQUEST, broken.detail()),
    })
}

/// A refused create or guarded write, as the caller reads it.
#[must_use]
pub fn refused(refusal: Refused) -> Refusal {
    refusal.current_state().map_or_else(
        || Refusal::coded(refusal.code(), refusal.detail()),
        |state| Refusal::conflict(refusal.code(), refusal.detail(), state),
    )
}

/// Renders one committed schedule with its entity tag.
#[must_use]
pub fn rendered(schedule: &Schedule, status: StatusCode, now: jiff::Timestamp) -> Response {
    (
        status,
        [(http::header::ETAG, schedule.etag())],
        Json(schedule.view(now)),
    )
        .into_response()
}

/// Renders an optional schedule write, refusing missing rows as `404`.
///
/// # Errors
/// `UZ-SCHED-002` when the fleet does not hold the schedule.
pub fn rendered_or(
    schedule: Option<&Schedule>,
    status: StatusCode,
    now: jiff::Timestamp,
) -> Result<Response, Refusal> {
    schedule.map_or_else(
        || Err(not_found()),
        |schedule| Ok(rendered(schedule, status, now)),
    )
}

/// Renders a delete result: `204 No Content` when deleted, `404` when absent.
///
/// # Errors
/// `UZ-SCHED-002` when the fleet does not hold the schedule.
pub fn deleted_or(deleted: bool) -> Result<Response, Refusal> {
    if deleted {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Err(not_found())
    }
}

/// Renders a conditional edit refusal with its fresh tag or bounded state.
#[must_use]
pub fn edit_refusal(error: afd_cron::Error) -> Refusal {
    if let Some(etag) = error.etag() {
        return Refusal::preconditioned(error.code(), error.detail(), etag);
    }
    if let Some(state) = error.current_state() {
        return Refusal::conflict(error.code(), error.detail(), state);
    }
    Refusal::at("schedule_edit_failed")(error)
}

/// The refusal a fleet earns for a schedule it did not create.
#[must_use]
pub fn not_fleet_owned() -> Refusal {
    Refusal::coded(error_code::SCHEDULE_NOT_FLEET_OWNED, DETAIL_NOT_FLEET_OWNED)
}

/// The refusal a schedule the fleet does not hold earns.
#[must_use]
pub fn not_found() -> Refusal {
    refused(Refused::NoSuchFleet)
}

#[cfg(test)]
mod tests;
