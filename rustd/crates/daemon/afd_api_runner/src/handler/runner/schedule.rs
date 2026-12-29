//! `/v1/runners/me/runs/{run_id}/schedules` — a running fleet keeping its
//! own follow-ups on the daemon's schedule plane.
//!
//! # The fleet is the run's
//!
//! Every verb here proves the run first (`afd_fleet::run::Standing`) and
//! acts on the fleet that run runs. Nothing in a body or a query names a
//! fleet, so a runner cannot reach another fleet's schedules, and a holder a
//! reassignment has superseded is refused before any schedule is read.
//!
//! # A fleet reads every schedule and changes only its own
//!
//! The list shows a person's schedules beside the fleet's, each naming its
//! source, so the model plans around what exists. An edit or a delete of a
//! schedule a person made answers `UZ-SCHED-010`. The native PostgreSQL store
//! and every rendering are the tenant surface's own, so a schedule a fleet
//! made behaves exactly as one a person made.
//!
//! # What a fleet writes is masked
//!
//! A schedule's message is the prompt a later run reads, and it is stored in
//! PostgreSQL. Every declared secret of the fleet is masked out of it before
//! storage, as a message to a thread is.
//!
//! [`create`] and [`list`] are here, with the helpers the sibling verbs share;
//! the edit and the delete are in `schedule_edit`, the runs in `schedule_run`.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code::{self, ErrorCode};
use af_core::id::Uuid7;
use af_wire::schedule_verb::{QUERY_FENCING_TOKEN, ScheduleCreateRequest};
use afd_api_wire::page::CursorPage;
use afd_cron::model::DEFAULT_TIMEZONE;
use afd_cron::{NewSchedule, Refused, Source, validate};
use afd_fleet::run::Standing;
use afd_fleet::run::effect::{Effect, Landing};
use afd_fleet::run::write_fence::WriteFence;
use afd_http::handler::schedule::{checked, not_fleet_owned, not_found, refused, rendered};
use afd_http::handler::{Refusal, parameter, parse_id, read_strict_body};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::effect;
use crate::auth::RunnerIdentity;
use crate::services::{FleetSchedules as _, RunPlane as _, RunnerPlane};

/// The scoped event a schedules verb that failed is logged under.
pub(super) const EVENT_FAILED: &str = "runner_schedules_failed";

/// A fleet created a schedule.
const EVENT_CREATED: &str = "fleet_schedule_created";

/// A fleet's schedule write was refused for a bound, an owner or a field.
const EVENT_REFUSED: &str = "fleet_schedule_refused";

/// The refusal a body this verb cannot read earns.
pub(super) const DETAIL_MALFORMED: &str = "Malformed schedules body";

/// The refusal a run path segment that is not an identifier earns: one
/// spelling for every run-addressed verb.
pub(super) const DETAIL_RUN_ID: &str = "run_id must be a valid UUIDv7";

/// The refusal a schedule path segment that is not an identifier earns.
const DETAIL_SCHEDULE_ID: &str = "schedule_id must be a valid UUIDv7";

/// The refusal a read or a delete without its fence earns.
pub(super) const DETAIL_FENCE: &str = "fencing_token must be the run's fencing token";

/// The view a create and an edit answer with.
#[cfg(feature = "openapi")]
pub(super) const SAVED: &str = "The saved schedule and its next scheduled run";

/// What [`create`] documents on the `OpenAPI` surface.
#[cfg(feature = "openapi")]
const CREATE_DESCRIPTION: &str = const_format::concatcp!(
    "Creates a schedule for the assigned fleet and arms its backing timer. ",
    "Source is `fleet`; secret values are masked in its message. `once` retires the ",
    "schedule after its first delivery. Each call creates one schedule: a request ",
    "repeating its `item_id` and `call_number` returns the first request's schedule ",
    "and creates nothing.",
);

/// Creates a schedule for the fleet the run runs.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_SCHEDULES,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_create_schedule",
    summary = "Create a schedule for the running fleet",
    description = CREATE_DESCRIPTION,
    request_body = ScheduleCreateRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 201, description = SAVED, body = afd_api_wire::schedule::View<'_>),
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
    let request: ScheduleCreateRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED))?;
    let now = services.now();
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    let timezone = request.timezone.as_deref().unwrap_or(DEFAULT_TIMEZONE);
    checked_for(
        &run,
        validate::Fields {
            expression: Some(&request.cron),
            timezone: Some(timezone),
            message: Some(&request.message),
        },
    )?;
    let message = masked(&*services, &run, &request.message).await?;
    let guard = write_fence(runner.id(), &run_id, request.fencing_token)?;
    let item_id = effect::item_id(&request.item_id)?;
    let call = afd_fleet::run::effect::asked(&body, &[]);
    let item = Effect {
        item_id: &item_id,
        call_number: request.call_number,
        fencing_token: request.fencing_token,
        tool: effect::SCHEDULE_CREATE,
        call: &call,
        landing: Landing::OncePerTurn,
    };
    let claimed = match effect::claimed(&*services, &run, item, StatusCode::CREATED).await? {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    let answered = create_once(&*services, &run, &item_id, &request, &message, now, &guard).await;
    let kept = ScheduleCreateRequest {
        message: Cow::Borrowed(&message),
        ..request
    };
    effect::landed(claimed, &kept, answered).await
}

/// Creates the schedule `request` asks for, its message `message`, masked.
///
/// The row takes the call's item as its id. A retry of a call whose create
/// committed but whose answer was never stored on the item finds that row
/// and answers it pushed again, so the call still makes one schedule.
async fn create_once<D: RunnerPlane>(
    services: &D,
    run: &Standing,
    item_id: &Uuid7,
    request: &ScheduleCreateRequest<'_>,
    message: &str,
    now: jiff::Timestamp,
    guard: &WriteFence,
) -> Result<Response, Refusal> {
    let timezone = request.timezone.as_deref().unwrap_or(DEFAULT_TIMEZONE);
    let created = services
        .schedules()
        .create_guarded(
            &run.workspace_id,
            item_id,
            NewSchedule {
                fleet: &run.fleet_id,
                source: Source::Fleet,
                cron: &request.cron,
                timezone,
                message,
                once: request.once,
                exact_timing: false,
                max_iterations: None,
                daemon: true,
            },
            now,
            guard,
        )
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    let schedule = created.map_err(refused_for(run))?;
    log_written(run, &schedule.schedule_id, EVENT_CREATED);
    Ok(rendered(&schedule, StatusCode::CREATED, now))
}

/// Lists every schedule of the fleet the run runs.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = af_wire::paths::RUN_SCHEDULES,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_list_schedules",
    summary = "List the running fleet's schedules",
    description = concat!(
        "Lists the assigned fleet's schedules oldest first. `source` is `api` for ",
        "user-created schedules or `fleet` for fleet-created schedules. This runner can ",
        "change only `fleet` schedules. Continue with `starting_after` and `limit`.",
    ),
    params(
        afd_http::openapi::path::Run,
        afd_http::openapi::query::Fence,
        ("starting_after" = Option<String>, Query, description = "Use the previous response's `next_cursor` unchanged."),
        ("limit" = Option<u32>, Query, description = "Page size, 1 to 100. Defaults to 50. A page also ends once its messages pass 1 MiB."),
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = CursorPage<afd_api_wire::schedule::View<'_>>),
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
        .list(&run.workspace_id, &run.fleet_id, &walk)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    let now = services.now();
    Ok(Json(CursorPage {
        items: page.rows.iter().map(|row| row.view(now)).collect(),
        total: None,
        next_cursor: page.next_cursor(),
    })
    .into_response())
}

/// Proves `run_id` is `runner`'s live run under `token`.
pub(super) async fn standing<D: RunnerPlane>(
    services: &D,
    runner: &Uuid7,
    run_id: &str,
    token: u64,
) -> Result<Standing, Refusal> {
    services
        .runs()
        .standing(runner, run(run_id)?, token, None)
        .await
        .map_err(Refusal::conflict_or_at(
            EVENT_FAILED,
            |error: &afd_fleet::Error| {
                (error.code() == error_code::RUN_STALE_FENCING_TOKEN).then_some("superseded")
            },
        ))
}

/// The run a write under `run_id` proves again, on the write's own
/// transaction: [`standing`] lets go, and a reassignment can land before the write.
pub(super) fn write_fence(runner: &Uuid7, run_id: &str, token: u64) -> Result<WriteFence, Refusal> {
    Ok(WriteFence::new(runner.clone(), run(run_id)?, token))
}

/// A refusal of a write the fleet asked for, logged against its run.
pub(super) fn refused_for(run: &Standing) -> impl FnOnce(Refused) -> Refusal + '_ {
    move |refusal| {
        log_refused(run, refusal.code());
        refused(refusal)
    }
}

/// The run a path names.
pub(super) fn run(raw: &str) -> Result<Uuid7, Refusal> {
    parse_id(raw, DETAIL_RUN_ID)
}

/// `fields` checked, a refusal logged against the run's fleet.
pub(super) fn checked_for(run: &Standing, fields: validate::Fields<'_>) -> Result<(), Refusal> {
    checked(fields).inspect_err(|_invalid| log_refused(run, error_code::INVALID_REQUEST))
}

/// `text` with the run's fleet's declared secrets masked.
pub(super) async fn masked<D: RunnerPlane>(
    services: &D,
    run: &Standing,
    text: &str,
) -> Result<String, Refusal> {
    services
        .runs()
        .masked(run, text)
        .await
        .map_err(Refusal::at(EVENT_FAILED))
}

/// Logs a schedule the fleet wrote, under `event`; never its message.
pub(super) fn log_written(run: &Standing, schedule: &Uuid7, event: &'static str) {
    // Hoisted: see the `tracing` note in the workspace Cargo.toml.
    let fleet_id = run.fleet_id.as_str();
    let schedule_id = schedule.as_str();
    let agentsfleet_turn_id = run.turn_id.as_str();
    tracing::info!(fleet_id, schedule_id, agentsfleet_turn_id, event);
}

/// The schedule a path names.
pub(super) fn schedule_id(raw: &str) -> Result<Uuid7, Refusal> {
    parse_id(raw, DETAIL_SCHEDULE_ID)
}

/// The fence a read or a delete carries in its query.
pub(super) fn fence(query: Option<&str>) -> Result<u64, Refusal> {
    parameter(query.unwrap_or_default(), QUERY_FENCING_TOKEN)
        .and_then(|token| token.parse().ok())
        .ok_or_else(|| Refusal::malformed(DETAIL_FENCE))
}

/// Refuses unless `schedule` is the run's fleet's, and one the fleet made.
pub(super) async fn fleet_owned<D: RunnerPlane>(
    services: &D,
    run: &Standing,
    schedule: &Uuid7,
) -> Result<(), Refusal> {
    let found = services
        .schedules()
        .one(&run.workspace_id, &run.fleet_id, schedule)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?
        .ok_or_else(not_found)?;
    if found.source == Source::Fleet {
        Ok(())
    } else {
        log_refused(run, error_code::SCHEDULE_NOT_FLEET_OWNED);
        Err(not_fleet_owned())
    }
}

/// Logs a refused schedule write by its code; never the body.
pub(super) fn log_refused(run: &Standing, code: ErrorCode) {
    // Hoisted: see the `tracing` note in the workspace Cargo.toml.
    let fleet_id = run.fleet_id.as_str();
    let error_code = code.as_str();
    tracing::info!(fleet_id, error_code, event = EVENT_REFUSED);
}
