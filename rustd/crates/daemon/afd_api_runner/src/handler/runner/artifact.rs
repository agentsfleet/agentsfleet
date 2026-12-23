//! Each transfer is separate from the report so a refused file never loses the answer.
use crate::{
    auth::RunnerIdentity,
    handler::{malformed, refuse},
    services::RunnerPlane,
};
#[cfg(feature = "openapi")]
use af_wire::artifact::Progress;
use af_wire::artifact::{Action, Transfer};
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
    summary="Resume a reported file with an LF-terminated JSON transfer header followed by raw block bytes",
    request_body(content=String,content_type="application/octet-stream"),
    params(afd_http::openapi::path::Run),
    responses(
        (status=200,description="Durable byte cursor and transfer state",body=Progress),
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
    let Some(split) = body.iter().position(|byte| *byte == b'\n') else {
        return malformed("Missing generated file header");
    };
    let (header, payload) = body.split_at(split);
    let Ok(input) = afd_http::handler::read_strict_body::<Transfer>(header) else {
        return malformed("Invalid generated file header");
    };
    if !matches!(input.action, Action::Append(_)) && payload.len() != 1 {
        return malformed("Unexpected generated file bytes");
    }
    let run = match super::schedule::run(&run_id) {
        Ok(id) => id,
        Err(error) => return error.into_response(),
    };
    match services
        .artifact_store()
        .transfer(runner.id(), &run, input, body.slice(split + 1..))
        .await
    {
        Ok(progress) => axum::Json(progress).into_response(),
        Err(error) => refuse(&error, "runner_artifact_failed"),
    }
}
