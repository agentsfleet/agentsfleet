//! `POST /v1/runners/me/runs/{run_id}/subagents/messages` — deliver a message
//! to a parent, child, or peer lane in the same conversation tree.

use std::borrow::Cow;
use std::sync::Arc;

use af_validate::Sentences;
use af_wire::subagent_verb::{SubagentMessageRequest, SubagentMessageResponse};
use afd_fleet::subagent::{DeliveredMessage, SendSubagentMessage};
use afd_http::handler::{Refusal, parse_id};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::{DETAIL_OPERATION_ID, DETAIL_RECIPIENT_ID, EVENT_FAILED, claim_op, parse_validated};
use crate::auth::RunnerIdentity;
use crate::handler::runner::effect;
use crate::handler::runner::schedule::{masked, standing, write_fence};
use crate::services::{RunPlane as _, RunnerPlane};

const DETAIL_MALFORMED: &str = "Malformed subagent message body";
const DETAIL_MESSAGE: &str = "message must be 1 to 1,048,576 characters with no NUL";

/// The sentence each field out of its bounds earns.
const INVALID: Sentences = Sentences::new(
    &[
        ("recipient_lane_id", DETAIL_RECIPIENT_ID),
        ("message", DETAIL_MESSAGE),
    ],
    DETAIL_OPERATION_ID,
);

/// Delivers a cross-lane message within the held run's conversation tree.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_SUBAGENT_MESSAGES,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_send_subagent_message",
    summary = "Send a message to a parent, child, or peer subagent lane",
    request_body = SubagentMessageRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 202, description = "Message queued and recipient woken if idle", body = SubagentMessageResponse<'_>),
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
    let request: SubagentMessageRequest<'_> = parse_validated(&body, DETAIL_MALFORMED, INVALID)?;
    let run = standing(&*services, runner.id(), &run_id, request.fencing_token).await?;
    let op_id = effect::item_id(&request.operation_id)?;
    let recipient = parse_id(&request.recipient_lane_id, DETAIL_RECIPIENT_ID)?;
    let guard = write_fence(runner.id(), &run_id, request.fencing_token)?;
    let message = masked(&*services, &run, &request.message).await?;
    let claim_key = (&op_id, request.call_number, request.fencing_token);
    let claimed = match claim_op(
        &*services,
        &run,
        claim_key,
        effect::SUBAGENT_MESSAGE,
        &body,
        StatusCode::ACCEPTED,
    )
    .await?
    {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    let send = SendSubagentMessage {
        recipient_lane_id: &recipient,
        message: &message,
    };
    let answered = services
        .runs()
        .send_subagent_message(&run, send, &guard, services.now())
        .await
        .map(accepted_response)
        .map_err(Refusal::at(EVENT_FAILED));
    let kept = SubagentMessageRequest {
        message: Cow::Borrowed(&message),
        ..request
    };
    effect::landed(claimed, &kept, answered).await
}

fn accepted_response(done: DeliveredMessage) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(SubagentMessageResponse {
            message_id: Cow::Owned(done.message_id.into()),
            recipient_lane_id: Cow::Owned(done.recipient_lane_id.into()),
            direction: Cow::Borrowed(done.direction.as_str()),
            woke: done.woke,
        }),
    )
        .into_response()
}
