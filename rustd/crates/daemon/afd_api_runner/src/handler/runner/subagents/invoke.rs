//! `POST /v1/runners/me/runs/{run_id}/subagents` — spawn a cross-turn async
//! subagent lane beneath the caller's lane.

use std::borrow::Cow;
use std::sync::Arc;

use af_validate::Sentences;
use af_wire::subagent_verb::{SubagentInvokeRequest, SubagentInvokeResponse};
use afd_fleet::subagent::{InvokeSubagent, SpawnedSubagent};
use afd_http::handler::Refusal;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::{DETAIL_OPERATION_ID, EVENT_FAILED, claim_op, parse_validated};
use crate::auth::RunnerIdentity;
use crate::handler::runner::effect;
use crate::handler::runner::schedule::{masked, standing, write_fence};
use crate::services::{RunPlane as _, RunnerPlane};

const DETAIL_MALFORMED: &str = "Malformed subagent invocation body";
const DETAIL_TYPE_NAME: &str = "type_name must be 1 to 2,668 bytes with no NUL";
const DETAIL_ROLE: &str = "role must be 1 to 2,668 bytes with no NUL";
const DETAIL_PROMPT: &str = "prompt must be 1 to 1,048,576 characters with no NUL";
const DETAIL_MODEL: &str = "model must be 1 to 2,668 bytes with no NUL";

/// The sentence each field out of its bounds earns.
const INVALID: Sentences = Sentences::new(
    &[
        ("type_name", DETAIL_TYPE_NAME),
        ("role", DETAIL_ROLE),
        ("prompt", DETAIL_PROMPT),
        ("model", DETAIL_MODEL),
    ],
    DETAIL_OPERATION_ID,
);

/// Spawns a cross-turn asynchronous subagent lane beneath the held run.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_SUBAGENTS,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_invoke_subagent",
    summary = "Spawn an asynchronous subagent lane",
    request_body = SubagentInvokeRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 201, description = "Spawned subagent lane metadata", body = SubagentInvokeResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 403, description = "Requested capability or model exceeds parent policy"),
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
    let request: SubagentInvokeRequest<'_> = parse_validated(&body, DETAIL_MALFORMED, INVALID)?;
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    let op_id = effect::item_id(&request.operation_id)?;
    let guard = write_fence(runner.id(), &run_id, request.fencing_token)?;
    let prompt = masked(&*services, &run, &request.prompt).await?;
    let claim_key = (&op_id, request.call_number, request.fencing_token);
    let claimed = match claim_op(
        &*services,
        &run,
        claim_key,
        effect::SUBAGENT_INVOKE,
        &body,
        StatusCode::CREATED,
    )
    .await?
    {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    let invoke = InvokeSubagent {
        type_name: request.type_name.as_deref(),
        role: &request.role,
        prompt: &prompt,
        model: request.model.as_deref(),
        workspace: request.workspace,
    };
    let answered = services
        .runs()
        .invoke_subagent(&run, invoke, &guard, services.now())
        .await
        .map(spawned_response)
        .map_err(Refusal::at(EVENT_FAILED));
    let kept = SubagentInvokeRequest {
        prompt: Cow::Borrowed(&prompt),
        ..request
    };
    effect::landed(claimed, &kept, answered).await
}

fn spawned_response(child: SpawnedSubagent) -> Response {
    (
        StatusCode::CREATED,
        Json(SubagentInvokeResponse {
            conversation_id: Cow::Owned(child.conversation_id.into()),
            role: Cow::Owned(child.role),
            workspace_mode: child.workspace_mode,
            status: Cow::Owned(child.status),
        }),
    )
        .into_response()
}
