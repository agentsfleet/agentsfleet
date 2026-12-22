//! `/v1/runners/me/runs/{run_id}/timers` — durable PostgreSQL one-shot timers
//! and recurring crons armed by the running fleet.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::schedule_verb::{
    TimerCancelCondition, TimerCreateRequest, TimerCreated, TimerListResponse, TimerSummary,
};
use afd_cron::model::DEFAULT_TIMEZONE;
use afd_cron::timer::next_cron_fire;
use afd_cron::{CancelCondition, NewSchedule, NewTimer, Source, Timer, TimerType, validate};
use afd_fleet::run::Standing;
use afd_fleet::run::effect::{Effect, Landing};
use afd_http::handler::schedule::{checked, not_fleet_owned};
use afd_http::handler::{Refusal, parse_id, read_strict_body};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;
use jiff::SignedDuration;

use super::effect;
use super::schedule::{fence, masked, refused_for, standing, write_fence};
use crate::auth::RunnerIdentity;
use crate::services::{FleetSchedules as _, RunnerPlane};

const EVENT_FAILED: &str = "runner_timers_failed";
const EVENT_CREATED: &str = "fleet_timer_created";
const EVENT_CANCELLED: &str = "fleet_timer_cancelled";

const DETAIL_MALFORMED: &str = "Malformed timer body";
const DETAIL_TIMER_ID: &str = "timer_id must be a valid UUIDv7";
const DETAIL_PROMPT: &str = "prompt must be 1 to 4096 characters with no NUL";
const DETAIL_MODE: &str = "Specify exactly one of duration_seconds or cron_expression";
const DETAIL_DURATION: &str = "duration_seconds must be between 1 and 31536000";
const DETAIL_SENDER_REQUIRED: &str =
    "cancel_sender_id must be a valid UUIDv7 when timer_condition is sender";
const DETAIL_SENDER_FORBIDDEN: &str =
    "cancel_sender_id is only allowed when timer_condition is sender";
const DETAIL_MAX_ITERATIONS: &str = "max_iterations must be at least 1";
const DETAIL_CRON_NEVER: &str = "cron_expression has no upcoming fire instant";
const DETAIL_NOT_FOUND: &str = "Timer not found";

/// Maximum allowed one-shot timer delay (365 days in seconds).
const MAX_DURATION_SECONDS: u64 = 365 * 86_400;
/// Maximum prompt byte length.
const MAX_PROMPT_BYTES: usize = 4_096;

struct ValidatedTimer<'a> {
    timer_type: TimerType,
    fire_at: jiff::Timestamp,
    cancel_condition: CancelCondition,
    cancel_sender_id: Option<Uuid7>,
    cron_expression: Option<&'a str>,
    timezone: Option<&'a str>,
}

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
    params(afd_http::openapi::path::Run, afd_http::openapi::query::Fence),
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
    let token = fence(query.as_deref())?;
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    let timers = services
        .schedules()
        .list_timers(&run.fleet_id)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    Ok(Json(TimerListResponse {
        timers: timers.into_iter().map(summary_of).collect(),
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

fn validate_create<'a>(
    request: &'a TimerCreateRequest<'a>,
    timer_id: &Uuid7,
    now: jiff::Timestamp,
) -> Result<ValidatedTimer<'a>, Refusal> {
    let prompt = request.prompt.trim();
    if prompt.is_empty() || request.prompt.len() > MAX_PROMPT_BYTES || request.prompt.contains('\0')
    {
        return Err(Refusal::malformed(DETAIL_PROMPT));
    }
    if request.max_iterations == Some(0) {
        return Err(Refusal::malformed(DETAIL_MAX_ITERATIONS));
    }
    match (request.duration_seconds, request.cron_expression.as_deref()) {
        (Some(seconds), None) => validate_one_shot(request, seconds, now),
        (None, Some(cron)) => validate_cron(request, timer_id, cron, now),
        _ => Err(Refusal::malformed(DETAIL_MODE)),
    }
}

fn validate_one_shot<'a>(
    request: &'a TimerCreateRequest<'a>,
    seconds: u64,
    now: jiff::Timestamp,
) -> Result<ValidatedTimer<'a>, Refusal> {
    if seconds == 0 || seconds > MAX_DURATION_SECONDS {
        return Err(Refusal::malformed(DETAIL_DURATION));
    }
    let condition = match request.timer_condition.unwrap_or_default() {
        TimerCancelCondition::Never => CancelCondition::Never,
        TimerCancelCondition::Any => CancelCondition::Any,
        TimerCancelCondition::Sender => CancelCondition::Sender,
    };
    let cancel_sender_id = match (condition, request.cancel_sender_id.as_deref()) {
        (CancelCondition::Sender, Some(raw)) => Some(parse_id(raw, DETAIL_SENDER_REQUIRED)?),
        (CancelCondition::Sender, None) => return Err(Refusal::malformed(DETAIL_SENDER_REQUIRED)),
        (_, Some(_)) => return Err(Refusal::malformed(DETAIL_SENDER_FORBIDDEN)),
        (_, None) => None,
    };
    let span = SignedDuration::from_secs(i64::try_from(seconds).unwrap_or(i64::MAX));
    let fire_at = now
        .checked_add(span)
        .map_err(|_overflow| Refusal::malformed(DETAIL_DURATION))?;
    Ok(ValidatedTimer {
        timer_type: TimerType::OneShot,
        fire_at,
        cancel_condition: condition,
        cancel_sender_id,
        cron_expression: None,
        timezone: None,
    })
}

fn validate_cron<'a>(
    request: &'a TimerCreateRequest<'a>,
    timer_id: &Uuid7,
    cron: &'a str,
    now: jiff::Timestamp,
) -> Result<ValidatedTimer<'a>, Refusal> {
    if request
        .timer_condition
        .is_some_and(|cond| cond != TimerCancelCondition::Never)
    {
        return Err(Refusal::malformed(
            "cron timers do not support timer_condition other than never",
        ));
    }
    if request.cancel_sender_id.is_some() {
        return Err(Refusal::malformed(DETAIL_SENDER_FORBIDDEN));
    }
    let timezone = request.timezone.as_deref().unwrap_or(DEFAULT_TIMEZONE);
    checked(validate::Fields {
        expression: Some(cron),
        timezone: Some(timezone),
        message: Some(&request.prompt),
    })?;
    let fire_at = next_cron_fire(timer_id, 0, cron, timezone, now, request.exact_timing)
        .ok_or_else(|| Refusal::malformed(DETAIL_CRON_NEVER))?;
    Ok(ValidatedTimer {
        timer_type: TimerType::Cron,
        fire_at,
        cancel_condition: CancelCondition::Never,
        cancel_sender_id: None,
        cron_expression: Some(cron),
        timezone: Some(timezone),
    })
}

fn summary_of(timer: Timer) -> TimerSummary<'static> {
    TimerSummary {
        timer_id: Cow::Owned(timer.schedule_id.unwrap_or(timer.id).into()),
        timer_type: Cow::Borrowed(timer.timer_type.as_str()),
        prompt: Cow::Owned(timer.prompt),
        fire_at: timer.fire_at,
        cancel_condition: match timer.cancel_condition {
            CancelCondition::Never => TimerCancelCondition::Never,
            CancelCondition::Any => TimerCancelCondition::Any,
            CancelCondition::Sender => TimerCancelCondition::Sender,
        },
        cancel_sender_id: timer.cancel_sender_id.map(|id| Cow::Owned(id.into())),
        cron_expression: timer.cron_expression.map(Cow::Owned),
        timezone: timer.timezone.map(Cow::Owned),
        exact_timing: timer.exact_timing,
        max_iterations: timer.max_iterations,
        fired_count: timer.fired_count,
        daemon: timer.daemon,
        created_at: timer.created_at,
    }
}

fn log_timer(run: &Standing, timer: &Uuid7, event: &'static str) {
    let fleet_id = run.fleet_id.as_str();
    let timer_id = timer.as_str();
    let agentsfleet_turn_id = run.turn_id.as_str();
    tracing::info!(fleet_id, timer_id, agentsfleet_turn_id, event);
}

#[cfg(test)]
mod validate_cron_tests {
    use super::*;

    #[test]
    fn cron_timer_refuses_non_never_cancel_condition() {
        let timer_id =
            Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011").unwrap_or_else(|_| unreachable!());
        let request = TimerCreateRequest {
            fencing_token: 1,
            item_id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1012"),
            call_number: 1,
            duration_seconds: None,
            cron_expression: Some(Cow::Borrowed("*/5 * * * *")),
            timezone: None,
            prompt: Cow::Borrowed("check status"),
            timer_condition: Some(TimerCancelCondition::Any),
            cancel_sender_id: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
        };
        let now = jiff::Timestamp::constant(1_773_565_470, 0);
        assert!(
            validate_cron(&request, &timer_id, "*/5 * * * *", now)
                .err()
                .is_some()
        );
    }
}

#[cfg(test)]
mod finish_created_tests {
    use super::*;

    fn id(text: &str) -> Uuid7 {
        Uuid7::parse(text).unwrap_or_else(|_| unreachable!())
    }

    /// A write the store refused answers that refusal's own status, whichever
    /// kind of timer asked.
    #[test]
    fn a_refused_create_answers_its_own_status() {
        let run = Standing {
            run_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1021"),
            lane_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1022"),
            fleet_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1022"),
            workspace_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1023"),
            tenant_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1024"),
            model: "fixture".to_owned(),
            turn_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1025"),
            actor: "fixture:operator".to_owned(),
        };
        for (refused, status) in [
            (afd_cron::Refused::Unheld, StatusCode::CONFLICT),
            (afd_cron::Refused::NoSuchFleet, StatusCode::NOT_FOUND),
        ] {
            let answered = finish_created(&run, Err(refused))
                .err()
                .map(|refusal| refusal.into_response().status());
            assert_eq!(answered, Some(status), "{refused:?}");
        }
    }
}
