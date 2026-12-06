//! Run-fenced lifecycle control (`task_control`) over one task of the calling run's fleet.

use crate::{auth::RunnerIdentity, services::RunnerPlane};
use af_wire::durable_task::{
    DurableTaskControlAction, DurableTaskControlInput, DurableTaskControlResponse,
};
use afd_fleet::durable_task::{DurableTaskControl, DurableTaskRun};
use afd_http::handler::{Refusal, parse_id, read_strict_body};
use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    response::{IntoResponse as _, Response},
};
use http::{StatusCode, header};
use std::sync::Arc;

const EVENT: &str = "runner_task_control_failed";
const MALFORMED: &str = "Task control request exceeds its supported shape or action";

#[cfg_attr(feature = "openapi", utoipa::path(
    post, path = af_wire::paths::RUN_DURABLE_TASK_CONTROL, tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_control_durable_task", summary = "Pause, resume, or cancel a durable task from a fleet run",
    description = "Applies pause, resume, or cancel to a durable task owned by the calling run's fleet under the run's current fence.",
    params(
        ("run_id" = String, Path, description = "Current run UUIDv7."),
        ("durable_task_id" = String, Path, description = "Durable task UUIDv7 in this fleet."),
    ),
    request_body = DurableTaskControlInput,
    responses(
        (status = 200, body = DurableTaskControlResponse, description = "Task state updated"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn handle<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run, task)): Path<(String, String)>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let run_id = parse_id(&run, "run_id must be a UUIDv7")?;
    let durable_task_id = parse_id(&task, "durable_task_id must be a UUIDv7")?;
    let input: DurableTaskControlInput =
        read_strict_body(&body).map_err(|_invalid| Refusal::malformed(MALFORMED))?;
    let input = garde::Unvalidated::new(input)
        .validate()
        .map_err(|_invalid| Refusal::malformed(MALFORMED))?;
    let run = DurableTaskRun {
        runner_id: runner.id(),
        run_id: &run_id,
        fencing_token: input.fencing_token,
    };
    let control = match input.action {
        DurableTaskControlAction::Pause => DurableTaskControl::Pause,
        DurableTaskControlAction::Resume => DurableTaskControl::Resume,
        DurableTaskControlAction::Cancel => DurableTaskControl::Cancel,
    };
    let snapshot = services
        .tasks()
        .control_from_run(run, &durable_task_id, control)
        .await
        .map_err(Refusal::at(EVENT))?;
    let response = DurableTaskControlResponse {
        durable_task_id: snapshot.context.durable_task_id.into_owned(),
        state: snapshot.context.state,
        generation: snapshot.context.generation,
    };
    Ok((
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(response),
    )
        .into_response())
}
