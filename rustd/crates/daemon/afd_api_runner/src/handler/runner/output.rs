//! `PUT /v1/runners/me/runs/{run_id}/output` — a running fleet setting or
//! clearing its proactive output destination.

use std::borrow::Cow;
use std::sync::Arc;

use af_wire::output_verb::{SetOutputRequest, SetOutputResponse};
use afd_http::handler::{Refusal, read_strict_body};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::schedule::{standing, write_fence};
use crate::auth::RunnerIdentity;
use crate::services::{RunPlane as _, RunnerPlane};

const EVENT_FAILED: &str = "runner_output_failed";
const DETAIL_MALFORMED: &str = "Malformed output destination body";
const DETAIL_INVALID: &str = "provider and address must be within bounds";

/// Sets or clears the running fleet's proactive output destination.
#[cfg_attr(feature = "openapi", utoipa::path(
    put,
    path = af_wire::paths::RUN_OUTPUT,
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "runner_set_output",
    summary = "Set or clear the running fleet's proactive output destination",
    description = concat!(
        "Sets the connected provider, destination address, and delivery mode for proactive turns without a reply thread. ",
        "Send `provider: null` and `address: null` to clear the destination.",
    ),
    request_body = SetOutputRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 200, description = "Updated fleet output destination", body = SetOutputResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn handle<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let request: SetOutputRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED))?;
    let request = garde::Unvalidated::new(request)
        .validate()
        .map_err(|_invalid| Refusal::malformed(DETAIL_INVALID))?;
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    let guard = write_fence(runner.id(), &run_id, request.fencing_token)?;
    let updated = services
        .runs()
        .set_output(&run, &request, &guard)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    let response = SetOutputResponse {
        output_provider: updated.provider.map(Cow::Owned),
        output_address: updated.address.map(Cow::Owned),
        output_mode: updated.mode,
    };
    Ok((StatusCode::OK, Json(response)).into_response())
}
