//! `/v1/runners/me/runs/{run_id}/schedules/{schedule_id}/runs` — one
//! schedule's runs: the ones that ran, and a new one to fire it now.
//!
//! A run is an event whose actor is `cron:<schedule_id>`, which a `QStash` fire
//! and a run-now both record (`afd_cron::schedule_actor`). Running now admits
//! through the same producer `QStash`'s callback does, keyed by the event the
//! run runs, so a retried post, from this run or one a reassignment handed the
//! event to, answers the run it already created rather than a second one. A
//! run joins this list once a runner has taken it: until then it is queued
//! work, not history.
//!
//! # A run-now fires only what would fire
//!
//! The `QStash` callback drops a fire for a paused or retiring schedule and for
//! a fleet that will not take work, and a run-now answers those with a 409
//! rather than overriding them. A run a schedule started may not run one now
//! either: without that, each run could wake the next, and a fleet steered by
//! what it read could fan its own queue out without end.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use af_core::error_code;
use af_core::paging::{PagingRefusal, QUERY_LIMIT, QUERY_STARTING_AFTER};
use af_validate::Limit;
use af_wire::schedule_verb::{ScheduleRun, ScheduleRunRequest};
use af_wire::turn::TurnsResponse;
use afd_cron::{ACTOR_PREFIX, FireTarget, schedule_actor};
use afd_fleet::run::Standing;
use afd_fleet::run::effect::{Effect, Landing};
use afd_http::handler::schedule::not_found;
use afd_http::handler::{Refusal, parameter, read_strict_body};
use afd_state::FleetStatus;
use afd_turns::view::{Cursor, TurnRow, next_cursor};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::effect;
use super::schedule::{DETAIL_MALFORMED, EVENT_FAILED, fence, log_refused, schedule_id, standing};
use crate::auth::RunnerIdentity;
use crate::services::{FleetSchedules as _, RunnerPlane, WorkspaceTurns as _};

/// The refusal a schedule that would not fire on its own earns.
const DETAIL_NOT_RUNNABLE: &str =
    "This schedule is paused or being removed, so it does not run now; a person resumes it";

/// The refusal a run a schedule started earns when it runs one now.
const DETAIL_SCHEDULED_RUN: &str =
    "A run a schedule started cannot run a schedule now, so no schedule wakes its fleet in a loop";

/// The refusal a fleet that will not take work earns.
const DETAIL_FLEET_NOT_RUNNABLE: &str = "The fleet is not taking new work, so nothing runs now";

/// The `current_state` a run a schedule started names.
const STATE_SCHEDULED_RUN: &str = "scheduled_run";

/// The `current_state` a fleet whose stored status this build cannot read
/// names: refused as not runnable, as the `QStash` callback drops it.
const STATE_FLEET_UNREADABLE: &str = "unknown";

/// The refusal a cursor this daemon did not mint earns.
const DETAIL_CURSOR: &str = "starting_after must be a next_cursor this daemon returned";

/// The argument a run-now's item names its schedule under.
const SCHEDULE_ID: &str = "schedule_id";

/// What a run-now's turn key names after the schedule: the event the
/// asking run runs, so every retry of one run is one run, across a reassignment.
const RUN_KEY_PREFIX: &str = "run:";

/// Fires a schedule of the fleet's now.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_SCHEDULE_RUNS,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_run_schedule",
    summary = "Run a schedule now",
    description = concat!(
        "Starts the assigned fleet's schedule now. Repeating this request for the same ",
        "assigned event returns the same run.\n\n",
        "Paused or deleting schedules return `UZ-SCHED-011`. Schedule-triggered runs ",
        "receive the same error with `scheduled_run` to prevent loops. A fleet refusing ",
        "work returns `UZ-AGT-012`.\n\n",
        "A one-time schedule can start only once. Concurrent scheduled and manual starts ",
        "return the same run; later requests after retirement return 404.",
    ),
    request_body = ScheduleRunRequest<'_>,
    params(afd_http::openapi::path::RunSchedule),
    responses(
        (status = 201, description = "The run that was created", body = ScheduleRun<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn run<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run_id, schedule_id_raw)): Path<(String, String)>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let request: ScheduleRunRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED))?;
    let schedule = schedule_id(&schedule_id_raw)?;
    let now = services.now();
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    let item_id = effect::item_id(&request.item_id)?;
    let call = afd_fleet::run::effect::asked(&body, &[schedule.as_str()]);
    let item = Effect {
        item_id: &item_id,
        call_number: request.call_number,
        fencing_token: request.fencing_token,
        tool: effect::SCHEDULE_RUN,
        call: &call,
        landing: Landing::OncePerTurn,
    };
    // Before the schedule is read: a `once` schedule retires when it fires,
    // so a retry of the call that fired it must answer from its item.
    let claimed = match effect::claimed(&*services, &run, item, StatusCode::CREATED).await? {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    // Read by the schedule alone, so the fleet is checked here: a schedule of
    // another fleet answers exactly as one that never existed.
    let target = services
        .schedules()
        .fire_target(&schedule)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?
        .filter(|target| target.fleet == run.fleet_id)
        .ok_or_else(not_found)?;
    runnable(&run, &target)?;
    let key = format!("{RUN_KEY_PREFIX}{}", run.turn_id);
    let answered = services
        .schedules()
        .fire(&schedule, &target, &key, now)
        .await
        .map(|fired| {
            let started = ScheduleRun {
                turn_id: Cow::Owned(fired.turn_id),
            };
            (StatusCode::CREATED, Json(started)).into_response()
        })
        .map_err(Refusal::at(EVENT_FAILED));
    let fired = BTreeMap::from([(SCHEDULE_ID, schedule.as_str())]);
    effect::landed(claimed, &fired, answered).await
}

/// Lists one schedule's runs, newest first.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = af_wire::paths::RUN_SCHEDULE_RUNS,
    tag = afd_http::openapi::tag::SCHEDULES,
    operation_id = "runner_list_schedule_runs",
    summary = "List a schedule's runs",
    description = concat!(
        "Lists runs started by this schedule, newest first, with actor ",
        "`cron:<schedule_id>`. One-time schedules keep their history after retiring. ",
        "Continue with `starting_after` and `limit`.",
    ),
    params(afd_http::openapi::path::RunSchedule, afd_http::openapi::query::ScheduleRunsPage),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = TurnsResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn runs<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run_id, schedule_id_raw)): Path<(String, String)>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let query = query.unwrap_or_default();
    let schedule = schedule_id(&schedule_id_raw)?;
    let token = fence(Some(&query))?;
    // The parameter names and the ceiling are `af_core::paging`'s; the cursor
    // is the event store's own, because a run IS a history row and only that
    // store mints and reads its `next_cursor`. `Page::parse` decodes the core
    // cursor form, which no history page hands out.
    let ceiling = services.pages().list;
    let limit = Limit::parse(parameter(&query, QUERY_LIMIT), ceiling)
        .map_err(|_break| afd_http::paging::refused(PagingRefusal::Limit, ceiling))?;
    let cursor = parameter(&query, QUERY_STARTING_AFTER)
        .map(Cursor::decode)
        .transpose()
        .map_err(|_unminted| Refusal::malformed(DETAIL_CURSOR))?;
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    let rows = i64::from(limit);
    let page = services
        .events()
        .page_of_actor(
            &run.workspace_id,
            &run.fleet_id,
            &schedule_actor(&schedule),
            cursor.as_ref(),
            rows,
        )
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    // History outlives the row: a `once` schedule retires when it fires, and
    // its runs stay readable. Only an empty first page asks whether the
    // schedule exists, so an unknown or foreign id still answers 404.
    if page.is_empty() && cursor.is_none() {
        services
            .schedules()
            .one(&run.workspace_id, &run.fleet_id, &schedule)
            .await
            .map_err(Refusal::at(EVENT_FAILED))?
            .ok_or_else(not_found)?;
    }
    Ok(Json(TurnsResponse {
        items: page.iter().map(TurnRow::summary).collect(),
        next_cursor: next_cursor(&page, rows).map(|after| Cow::Owned(after.encode())),
    })
    .into_response())
}

/// Refuses a run-now the scheduler's own fire would not make, or one a
/// schedule's run asked for.
///
/// The fleet first, as the `QStash` callback orders it: a fleet that is not
/// active runs nothing, whatever its schedules say.
fn runnable(run: &Standing, target: &FireTarget) -> Result<(), Refusal> {
    let fleet = FleetStatus::parse(&target.fleet_status);
    if !fleet.is_some_and(FleetStatus::is_runnable) {
        log_refused(run, error_code::AGENTSFLEET_NOT_ACTIVE);
        return Err(Refusal::conflict(
            error_code::AGENTSFLEET_NOT_ACTIVE,
            DETAIL_FLEET_NOT_RUNNABLE,
            fleet.map_or(STATE_FLEET_UNREADABLE, FleetStatus::as_str),
        ));
    }
    if !target.desired_status.fires() {
        log_refused(run, error_code::SCHEDULE_NOT_RUNNABLE);
        return Err(Refusal::conflict(
            error_code::SCHEDULE_NOT_RUNNABLE,
            DETAIL_NOT_RUNNABLE,
            target.desired_status.as_str(),
        ));
    }
    if run.actor.starts_with(ACTOR_PREFIX) {
        log_refused(run, error_code::SCHEDULE_NOT_RUNNABLE);
        return Err(Refusal::conflict(
            error_code::SCHEDULE_NOT_RUNNABLE,
            DETAIL_SCHEDULED_RUN,
            STATE_SCHEDULED_RUN,
        ));
    }
    Ok(())
}
