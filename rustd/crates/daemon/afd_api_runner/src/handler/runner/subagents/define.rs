//! `POST /v1/runners/me/runs/{run_id}/subagent_roles` — define a reusable custom
//! subagent role scoped to the caller's root conversation lane.

use std::borrow::Cow;
use std::sync::Arc;

use af_validate::Sentences;
use af_wire::subagent_verb::{SubagentDefineRequest, SubagentDefineResponse};
use afd_fleet::subagent::{DefinedRole, NewSubagentRole};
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

const DETAIL_MALFORMED: &str = "Malformed subagent role body";
const DETAIL_NAME: &str = "name must be 1 to 2,668 bytes with no NUL";
const DETAIL_DESCRIPTION: &str = "description must be 1 to 1,048,576 characters with no NUL";
const DETAIL_SYSTEM_PROMPT: &str = "system_prompt must be 1 to 1,048,576 characters with no NUL";

/// The sentence each field out of its bounds earns.
const INVALID: Sentences = Sentences::new(
    &[
        ("name", DETAIL_NAME),
        ("description", DETAIL_DESCRIPTION),
        ("system_prompt", DETAIL_SYSTEM_PROMPT),
    ],
    DETAIL_OPERATION_ID,
);

/// Defines a custom subagent role for the held conversation tree.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_SUBAGENT_ROLES,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_define_subagent_role",
    summary = "Define a custom subagent role for the running conversation",
    request_body = SubagentDefineRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 201, description = "Registered subagent role", body = SubagentDefineResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 403, description = "Requested capabilities exceed parent policy"),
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
    let request: SubagentDefineRequest<'_> = parse_validated(&body, DETAIL_MALFORMED, INVALID)?;
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    let op_id = effect::item_id(&request.operation_id)?;
    let guard = write_fence(runner.id(), &run_id, request.fencing_token)?;
    let description = masked(&*services, &run, &request.description).await?;
    let system_prompt = masked(&*services, &run, &request.system_prompt).await?;
    let claim_key = (&op_id, request.call_number, request.fencing_token);
    let claimed = match claim_op(
        &*services,
        &run,
        claim_key,
        effect::SUBAGENT_DEFINE,
        &body,
        StatusCode::CREATED,
    )
    .await?
    {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    let role = NewSubagentRole {
        role_id: &op_id,
        name: &request.name,
        description: &description,
        system_prompt: &system_prompt,
    };
    let answered = services
        .runs()
        .define_subagent_role(&run, role, &guard, services.now())
        .await
        .map(created_response)
        .map_err(Refusal::at(EVENT_FAILED));
    let kept = SubagentDefineRequest {
        description: Cow::Borrowed(&description),
        system_prompt: Cow::Borrowed(&system_prompt),
        ..request
    };
    effect::landed(claimed, &kept, answered).await
}

fn created_response(role: DefinedRole) -> Response {
    (
        StatusCode::CREATED,
        Json(SubagentDefineResponse {
            role_id: Cow::Owned(role.role_id.into()),
            name: Cow::Owned(role.name),
        }),
    )
        .into_response()
}
