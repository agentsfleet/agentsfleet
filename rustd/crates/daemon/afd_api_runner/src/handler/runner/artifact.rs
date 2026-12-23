//! Each transfer is separate from the report so a refused file never loses the answer.
use crate::{
    auth::RunnerIdentity,
    handler::{malformed, refuse},
    services::RunnerPlane,
};
use af_wire::artifact::Publish;
use axum::{
    body::Bytes,
    extract::{Path, State},
    response::{IntoResponse as _, Response},
};
use std::sync::Arc;

#[cfg_attr(feature="openapi",utoipa::path(
    post, path=af_wire::paths::RUN_ARTIFACTS,
    tag=afd_http::openapi::tag::RUNNERS,
    operation_id="runner_publish_artifact",
    summary="Save one generated file under the active run lease",
    request_body=Publish,
    params(afd_http::openapi::path::Run),
    responses(
        (status=204,description=afd_http::openapi::NO_CONTENT),
        (status=400,description=afd_http::openapi::BAD_REQUEST),
        (status=404,description=afd_http::openapi::NOT_FOUND),
        (status=409,description=afd_http::openapi::CONFLICT),
        (status=413,description=afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status=503,description="Private storage unavailable"),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn handle<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(input) = afd_http::handler::read_strict_body::<Publish>(&body) else {
        return malformed("Malformed generated file");
    };
    let Ok(input) = garde::Unvalidated::new(input).validate() else {
        return malformed("Invalid generated file");
    };
    if af_wire::artifact::relative(&input.reference).is_none() {
        return malformed("Invalid generated file");
    }
    let run = match super::schedule::standing(
        services.as_ref(),
        runner.id(),
        &run_id,
        input.fencing_token,
    )
    .await
    {
        Ok(run) => run,
        Err(error) => return error.into_response(),
    };
    match services.artifact_store().publish(&run, &input).await {
        Ok(()) => http::StatusCode::NO_CONTENT.into_response(),
        Err(error) => refuse(&error, "runner_artifact_failed"),
    }
}
