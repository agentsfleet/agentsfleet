//! `/v1/runners/me/runs/{run_id}/timers` — durable PostgreSQL one-shot timers
//! and recurring crons armed by the running fleet.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::schedule_verb::{TimerCreateRequest, TimerCreated, TimerListResponse};
use afd_cron::model::DEFAULT_TIMEZONE;
use afd_cron::{NewSchedule, NewTimer, Source};
use afd_fleet::run::Standing;
use afd_fleet::run::effect::{Effect, Landing};
use afd_http::handler::schedule::not_fleet_owned;
use afd_http::handler::{Refusal, parse_id, read_strict_body};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

#[path = "timers_validate.rs"]
mod timers_validate;

use self::timers_validate::{ValidatedTimer, summary_of, validate_create};
use super::effect;
use super::schedule::{fence, masked, refused_for, standing, write_fence};
use crate::auth::RunnerIdentity;
use crate::services::{FleetSchedules as _, RunnerPlane};

const EVENT_FAILED: &str = "runner_timers_failed";
const EVENT_CREATED: &str = "fleet_timer_created";
const EVENT_CANCELLED: &str = "fleet_timer_cancelled";

const DETAIL_MALFORMED: &str = "Malformed timer body";
const DETAIL_TIMER_ID: &str = "timer_id must be a valid UUIDv7";
const DETAIL_NOT_FOUND: &str = "Timer not found";

/// Arms a one-shot PostgreSQL timer or recurring cron for the held fleet.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_TIMERS,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_create_timer",
    summary = "Arm a timer or recurring cron for the running fleet",
    request_body = TimerCreateRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 201, description = "Armed timer identifier and first fire instant", body = TimerCreated<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn create<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let request: TimerCreateRequest<'_> =
        read_strict_body(&body).map_err(|_malformed| Refusal::malformed(DETAIL_MALFORMED))?;
    let now = services.now();
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    let item_id = effect::item_id(&request.item_id)?;
    let validated = validate_create(&request, &item_id, now)?;
    let prompt = masked(&*services, &run, &request.prompt).await?;
    let guard = write_fence(runner.id(), &run_id, request.fencing_token)?;
    let call = afd_fleet::run::effect::asked(&body, &[]);
    let item = Effect {
        item_id: &item_id,
        call_number: request.call_number,
        fencing_token: request.fencing_token,
        tool: effect::TIMER_CREATE,
        call: &call,
        landing: Landing::OncePerTurn,
    };
    let claimed = match effect::claimed(&*services, &run, item, StatusCode::CREATED).await? {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    let run_uuid = super::schedule::run(&run_id)?;
    let answered = if let Some(cron) = validated.cron_expression {
        create_cron_schedule(
            &*services, &run, &item_id, cron, &validated, &request, &prompt, now, &guard,
        )
        .await
    } else {
        create_one_shot_timer(
            &*services, &run, &item_id, &run_uuid, &validated, &request, &prompt, &guard,
        )
        .await
    };
    let kept = TimerCreateRequest {
        prompt: Cow::Borrowed(&prompt),
        ..request
    };
    effect::landed(claimed, &kept, answered).await
}

#[expect(
    clippy::too_many_arguments,
    reason = "private helper splitting cron persistence out of `create`"
)]
async fn create_cron_schedule<D: RunnerPlane>(
    services: &D,
    run: &Standing,
    item_id: &Uuid7,
    cron: &str,
    validated: &ValidatedTimer<'_>,
    request: &TimerCreateRequest<'_>,
    prompt: &str,
    now: jiff::Timestamp,
    guard: &afd_fleet::run::write_fence::WriteFence,
) -> Result<Response, Refusal> {
    let timezone = validated.timezone.unwrap_or(DEFAULT_TIMEZONE);
    let max_iterations = request
        .max_iterations
        .map(|v| i32::try_from(v).unwrap_or(i32::MAX));
    let created = services
        .schedules()
        .create_guarded(
            &run.workspace_id,
            item_id,
            NewSchedule {
                fleet: &run.fleet_id,
                source: Source::Fleet,
                cron,
                timezone,
                message: prompt,
                once: false,
                exact_timing: request.exact_timing,
                max_iterations,
                daemon: request.daemon,
            },
            now,
            guard,
        )
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    finish_created(
        run,
        created.map(|schedule| {
            (
                schedule.schedule_id,
                schedule.next_fire_at.unwrap_or(validated.fire_at),
            )
        }),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "private helper splitting one-shot timer persistence out of `create`"
)]
async fn create_one_shot_timer<D: RunnerPlane>(
    services: &D,
    run: &Standing,
    item_id: &Uuid7,
    run_uuid: &Uuid7,
    validated: &ValidatedTimer<'_>,
    request: &TimerCreateRequest<'_>,
    prompt: &str,
    guard: &afd_fleet::run::write_fence::WriteFence,
) -> Result<Response, Refusal> {
    let created = services
        .schedules()
        .create_timer_guarded(
            NewTimer {
                id: Some(item_id),
                workspace_id: Some(&run.workspace_id),
                fleet_id: Some(&run.fleet_id),
                thread_id: Some(&run.lane_id),
                schedule_id: None,
                durable_task_id: None,
                timer_type: validated.timer_type,
                prompt,
                fire_at: validated.fire_at,
                cancel_condition: validated.cancel_condition,
                cancel_sender_id: validated.cancel_sender_id.as_ref(),
                cron_expression: validated.cron_expression,
                timezone: validated.timezone,
                exact_timing: request.exact_timing,
                max_iterations: request.max_iterations,
                daemon: request.daemon,
                created_by_run_id: Some(run_uuid),
            },
            guard,
        )
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    finish_created(run, created.map(|timer| (timer.id, timer.fire_at)))
}

fn finish_created(
    run: &Standing,
    created: Result<(Uuid7, jiff::Timestamp), afd_cron::Refused>,
) -> Result<Response, Refusal> {
    match created {
        Ok((timer_id, fire_at)) => {
            log_timer(run, &timer_id, EVENT_CREATED);
            Ok((
                StatusCode::CREATED,
                Json(TimerCreated {
                    timer_id: Cow::Owned(timer_id.into()),
                    fire_at,
                }),
            )
                .into_response())
        }
        Err(refusal) => Err(refused_for(run)(refusal)),
    }
}

/// Lists active user-visible timers for the held fleet.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = af_wire::paths::RUN_TIMERS,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_list_timers",
    summary = "List active timers for the running fleet",
    description = concat!(
        "Lists the fleet's active timers, the next to fire first. Continue with ",
        "`starting_after` and `limit`.",
    ),
    params(
        afd_http::openapi::path::Run,
        afd_http::openapi::query::Fence,
        ("starting_after" = Option<String>, Query, description = "Use the previous response's `next_cursor` unchanged."),
        ("limit" = Option<u32>, Query, description = "Page size, 1 to 100. Defaults to 50. A page also ends once its prompts pass 1 MiB."),
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = TimerListResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let query = query.unwrap_or_default();
    let token = fence(Some(&query))?;
    let walk = afd_http::paging::walk(&query, services.pages().list)?;
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    let page = services
        .schedules()
        .list_timers(&run.fleet_id, &walk)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    let next_cursor = page.next_cursor().map(Cow::Owned);
    Ok(Json(TimerListResponse {
        items: page.rows.into_iter().map(summary_of).collect(),
        total: None,
        next_cursor,
    })
    .into_response())
}

/// Cancels an active user-visible timer owned by the held fleet.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = af_wire::paths::RUN_TIMER,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_cancel_timer",
    summary = "Cancel an armed timer for the running fleet",
    params(afd_http::openapi::path::RunTimer, afd_http::openapi::query::Fence),
    responses(
        (status = 204, description = "Timer cancelled"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn cancel<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run_id, timer_id)): Path<(String, String)>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let token = fence(query.as_deref())?;
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    let timer = parse_id(&timer_id, DETAIL_TIMER_ID)?;
    if services
        .schedules()
        .one(&run.workspace_id, &run.fleet_id, &timer)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?
        .is_some_and(|schedule| schedule.source == Source::Api)
    {
        return Err(not_fleet_owned());
    }
    let guard = write_fence(runner.id(), &run_id, token)?;
    let cancelled = services
        .schedules()
        .delete_guarded(&run.fleet_id, &timer, &guard)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?
        .map_err(refused_for(&run))?;
    if !cancelled {
        return Err(Refusal::coded(
            error_code::SCHEDULE_NOT_FOUND,
            DETAIL_NOT_FOUND,
        ));
    }
    log_timer(&run, &timer, EVENT_CANCELLED);
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn log_timer(run: &Standing, timer: &Uuid7, event: &'static str) {
    let fleet_id = run.fleet_id.as_str();
    let timer_id = timer.as_str();
    let agentsfleet_turn_id = run.turn_id.as_str();
    tracing::info!(fleet_id, timer_id, agentsfleet_turn_id, event);
}

#[cfg(test)]
#[path = "timers_tests.rs"]
mod tests;
