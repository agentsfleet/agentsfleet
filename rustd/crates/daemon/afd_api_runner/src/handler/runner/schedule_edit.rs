//! `PATCH|DELETE /v1/runners/me/runs/{run_id}/schedules/{schedule_id}` —
//! a fleet changing or retiring a schedule it made.
//!
//! Both prove the run, then that the schedule is the fleet's and was made by
//! it (`super::schedule::fleet_owned`), then reconcile exactly as the tenant
//! surface does. A delete does not delete: it sets `deleting` and pushes, and
//! the row goes once `QStash` agrees — see `afd_cron::DesiredStatus::Deleting`.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::schedule_verb::SchedulePatchRequest;
use afd_cron::{Change, DesiredStatus, Reconciled, validate};
use afd_fleet::run::Standing;
use afd_fleet::run::effect::{Effect, Landing};
use afd_fleet::run::write_fence::WriteFence;
use afd_http::handler::schedule::held_or;
use afd_http::handler::{Refusal, read_strict_body};
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::response::Response;
use http::StatusCode;

use super::effect;
use super::schedule::{
    DETAIL_MALFORMED, EVENT_FAILED, checked_for, fence, fleet_owned, log_written, masked,
    refused_for, schedule_id, standing, write_fence,
};
use crate::auth::RunnerIdentity;
use crate::services::{FleetSchedules as _, RunnerPlane};

/// A fleet retired one of its schedules.
const EVENT_DELETED: &str = "fleet_schedule_deleted";

/// Changes a schedule the fleet made.
#[cfg_attr(feature = "openapi", utoipa::path(
    patch,
    path = af_wire::paths::RUN_SCHEDULE,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_update_schedule",
    summary = "Change a schedule the fleet made",
    description = concat!(
        "Updates supplied fields on a fleet-created schedule and synchronizes it with the ",
        "scheduler. Secret values are masked in the message. User-created schedules return ",
        "`UZ-SCHED-010`. A request repeating its `item_id` and `call_number` returns the ",
        "first request's answer and changes nothing again.",
    ),
    request_body = SchedulePatchRequest<'_>,
    params(afd_http::openapi::path::RunSchedule),
    responses(
        (status = 200, description = super::schedule::RECONCILED, body = afd_api_wire::schedule::View<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn update<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run_id, schedule_id_raw)): Path<(String, String)>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let request: SchedulePatchRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED))?;
    let schedule = schedule_id(&schedule_id_raw)?;
    let now = services.now();
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    checked_for(
        &run,
        validate::Fields {
            expression: request.cron.as_deref(),
            timezone: request.timezone.as_deref(),
            message: request.message.as_deref(),
        },
    )?;
    let item_id = effect::item_id(&request.item_id)?;
    let call = afd_fleet::run::effect::asked(&body, &[schedule.as_str()]);
    let item = Effect {
        item_id: &item_id,
        call_number: request.call_number,
        fencing_token: request.fencing_token,
        tool: effect::SCHEDULE_UPDATE,
        call: &call,
        landing: Landing::OncePerCall,
    };
    // Before the schedule is read: a retry of a call that changed it answers
    // from its item, even once a person has deleted the schedule since.
    let claimed = match effect::claimed(&*services, &run, item, StatusCode::OK).await? {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    fleet_owned(&*services, &run, &schedule).await?;
    let message = match request.message.as_deref() {
        Some(text) => Some(masked(&*services, &run, text).await?),
        None => None,
    };
    let guard = write_fence(runner.id(), &run_id, request.fencing_token)?;
    let change = Change {
        cron: request.cron.as_deref(),
        timezone: request.timezone.as_deref(),
        message: message.as_deref(),
        desired_status: request.paused.map(DesiredStatus::of_paused),
    };
    let answered = changed(&*services, &run, (&schedule, change), now, &guard).await;
    let kept = SchedulePatchRequest {
        message: message.map(Cow::Owned),
        ..request
    };
    effect::landed(claimed, &kept, answered).await
}

/// `change` made at `now` to the fleet's `schedule` under `guard`, answered
/// as the schedule now reads.
async fn changed<D: RunnerPlane>(
    services: &D,
    run: &Standing,
    (schedule, change): (&Uuid7, Change<'_>),
    now: jiff::Timestamp,
    guard: &WriteFence,
) -> Result<Response, Refusal> {
    let changed = services
        .schedules()
        .change_guarded(&run.fleet_id, schedule, change, now, guard)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?
        .map_err(refused_for(run))?;
    held_or(changed, StatusCode::OK, services.now())
}

/// Retires a schedule the fleet made.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = af_wire::paths::RUN_SCHEDULE,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_delete_schedule",
    summary = "Delete a schedule the fleet made",
    description = concat!(
        "Deletes a fleet-created schedule after the scheduler confirms removal. Returns 204 ",
        "when complete, or 200 with the schedule while removal is pending. User-created ",
        "schedules return `UZ-SCHED-010`.",
    ),
    params(afd_http::openapi::path::RunSchedule, afd_http::openapi::query::Fence),
    responses(
        (status = 200, description = super::schedule::RECONCILED, body = afd_api_wire::schedule::View<'_>),
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn remove<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run_id, schedule_id_raw)): Path<(String, String)>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let schedule = schedule_id(&schedule_id_raw)?;
    let token = fence(query.as_deref())?;
    let now = services.now();
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    fleet_owned(&*services, &run, &schedule).await?;
    let guard = write_fence(runner.id(), &run_id, token)?;
    let removed = services
        .schedules()
        .change_guarded(
            &run.fleet_id,
            &schedule,
            Change {
                desired_status: Some(DesiredStatus::Deleting),
                ..Change::default()
            },
            now,
            &guard,
        )
        .await
        .map_err(Refusal::at(EVENT_FAILED))?
        .map_err(refused_for(&run))?;
    // Logged once the row is gone: a delete QStash has not yet agreed to
    // answers the row, and a superseded one a conflict.
    if matches!(removed, Some(Reconciled::Removed)) {
        log_written(&run, &schedule, EVENT_DELETED);
    }
    held_or(removed, StatusCode::OK, services.now())
}
