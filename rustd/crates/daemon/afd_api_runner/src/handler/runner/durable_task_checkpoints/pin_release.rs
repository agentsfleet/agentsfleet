//! Release a restore's reader pin through the existing authenticated task owner.

use crate::{auth::RunnerIdentity, services::RunnerPlane};
use af_wire::durable_task::CheckpointPinReleaseQuery;
use afd_fleet::durable_task::DurableTaskRun;
use afd_http::handler::{Refusal, parse_id};
use axum::{
    extract::{Path, Query, State, rejection::QueryRejection},
    response::{IntoResponse as _, Response},
};
use http::StatusCode;
use std::sync::Arc;

#[cfg_attr(feature = "openapi", utoipa::path(
    delete, path = af_wire::paths::RUN_DURABLE_TASK_CHECKPOINT_PIN, tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_checkpoint_pin_release", summary = "Release a restore's reader pin",
    description = "Requires the current live run and the fence that owns the pin. A pin already released answers the same 204, so a lost reply is safe to repeat. A pin another run or an older fence owns is a conflict.",
    params(("run_id" = String, Path, description = "Native run UUIDv7."),
        ("checkpoint_id" = String, Path, description = "Native checkpoint UUIDv7."),
        ("pin_id" = String, Path, description = "Native pin UUIDv7."), CheckpointPinReleaseQuery),
    responses((status = 204, description = "The pin is released"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST), (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn handle<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run, checkpoint, pin)): Path<(String, String, String)>,
    query: Result<Query<CheckpointPinReleaseQuery>, QueryRejection>,
) -> Result<Response, Refusal> {
    let run_id = parse_id(&run, "run_id must be a UUIDv7")?;
    let checkpoint_id = parse_id(&checkpoint, "checkpoint_id must be a UUIDv7")?;
    let pin_id = parse_id(&pin, "pin_id must be a UUIDv7")?;
    let Query(value) = query.map_err(|_invalid| Refusal::malformed(super::MALFORMED))?;
    let input = garde::Unvalidated::new(value)
        .validate()
        .map_err(|_invalid| Refusal::malformed(super::MALFORMED))?;
    let run = DurableTaskRun {
        runner_id: runner.id(),
        run_id: &run_id,
        fencing_token: input.fencing_token,
    };
    services
        .tasks()
        .release_checkpoint_pin(run, &checkpoint_id, &pin_id)
        .await
        .map_err(Refusal::at(super::EVENT))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
