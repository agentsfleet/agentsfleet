//! Create, update, and delete native PostgreSQL schedules.
//!
//! Every write updates `fleet.schedules` and its active `loops.timers` row in
//! one PostgreSQL transaction. Validation runs before any write so an invalid
//! expression leaves no row behind.

use std::sync::Arc;

use af_core::error_code;
use afd_api_wire::schedule::Patch;
use afd_cron::{NewSchedule, validate};
use afd_http::handler::schedule::{checked, deleted_or, refused, rendered};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::Response;
use http::{HeaderMap, StatusCode};

use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::handler::fleet::detail::{FleetPath, parse_fleet_id};
use crate::services::{FleetSchedules as _, TenantPlane};

use super::support::{Create, SchedulePath};
use super::{DETAIL_INVALID_BODY, EVENT_WRITE};

/// What a create and an update both answer: the committed schedule row.
#[cfg(feature = "openapi")]
const SAVED: &str = "Saved schedule and its next scheduled run";

/// `POST …/schedules`.
///
/// # Errors
/// `UZ-REQ-001` for an invalid body or field, and the cap refusals the store answers.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/schedules",
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "create_fleet_schedule",
    summary = "Create a hosted schedule",
    description = "Saves a schedule and arms its backing timer in one transaction.",
    request_body = Create,
    params(
        afd_http::openapi::path::Fleet,
    ),
    responses(
        (status = 201, description = SAVED, body = afd_api_wire::schedule::View<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 412, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 422, description = afd_http::openapi::UNPROCESSABLE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn create<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;

    let input: Create = serde_json::from_slice(&body)
        .map_err(|_unreadable| Refusal::coded(error_code::INVALID_REQUEST, DETAIL_INVALID_BODY))?;
    if input.max_iterations.is_some_and(|max| max < 1) {
        return Err(Refusal::coded(
            error_code::INVALID_REQUEST,
            "max_iterations must be at least 1",
        ));
    }
    let timezone = input
        .timezone
        .unwrap_or_else(|| afd_cron::model::DEFAULT_TIMEZONE.to_owned());

    checked(validate::Fields {
        expression: Some(&input.cron),
        timezone: Some(&timezone),
        message: Some(&input.message),
    })?;

    let created = services
        .schedules()
        .create(
            &owned.workspace,
            NewSchedule {
                fleet: &fleet,
                source: afd_cron::Source::Api,
                cron: &input.cron,
                timezone: &timezone,
                message: &input.message,
                once: false,
                exact_timing: input.exact_timing,
                max_iterations: input.max_iterations,
                daemon: input.daemon,
            },
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    let schedule = created.map_err(refused)?;
    Ok(rendered(&schedule, StatusCode::CREATED, services.now()))
}

/// `PATCH …/schedules/{schedule_id}`.
///
/// # Errors
/// As [`create`], plus `UZ-SCHED-002` for a schedule this fleet does not hold.
#[cfg_attr(feature = "openapi", utoipa::path(
    patch,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/schedules/{schedule_id}",
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "update_fleet_schedule",
    summary = "Update a hosted schedule",
    description = "Updates schedule intent and refreshes its backing timer in one transaction.",
    request_body = Patch,
    params(
        afd_http::openapi::path::Schedule,
    ),
    responses(
        (status = 200, description = SAVED, body = afd_api_wire::schedule::View<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 412, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 422, description = afd_http::openapi::UNPROCESSABLE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn patch<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(SchedulePath {
        fleet_id,
        schedule_id,
    }): Path<SchedulePath>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let schedule = afd_http::handler::parse_id(&schedule_id, "schedule_id must be a valid UUIDv7")?;
    let input: Patch = crate::handler::input::body(&body)?;
    if input.max_iterations.is_some_and(|max| max < 1) {
        return Err(Refusal::coded(
            error_code::INVALID_REQUEST,
            "max_iterations must be at least 1",
        ));
    }
    checked(validate::Fields {
        expression: input.cron.as_deref(),
        timezone: input.timezone.as_deref(),
        message: input.message.as_deref(),
    })?;
    let expected = crate::handler::input::expected(&headers)?;
    let changed = services
        .schedules()
        .edit(
            afd_cron::EditRequest {
                workspace: &owned.workspace,
                fleet: &fleet,
                schedule: &schedule,
                expected,
                patch: &input,
            },
            services.now(),
        )
        .await
        .map_err(afd_http::handler::schedule::edit_refusal)?;
    Ok(rendered(&changed, StatusCode::OK, services.now()))
}

/// `DELETE …/schedules/{schedule_id}`.
///
/// # Errors
/// `UZ-SCHED-002` when the schedule is absent, or datastore failures.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/schedules/{schedule_id}",
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "delete_fleet_schedule",
    summary = "Delete a hosted schedule",
    description = "Deletes the schedule and removes its backing timers in one transaction.",
    params(
        afd_http::openapi::path::Schedule,
    ),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn purge<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(SchedulePath {
        fleet_id,
        schedule_id,
    }): Path<SchedulePath>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let schedule = afd_http::handler::parse_id(&schedule_id, "schedule_id must be a valid UUIDv7")?;

    let removed = services
        .schedules()
        .delete(&owned.workspace, &fleet, &schedule)
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    deleted_or(removed)
}
