//! `POST /v1/runners/me/runs/{run_id}/notifications` — a fleet sending one
//! push notification through the daemon without holding Pushover credentials.
//!
//! Each request names its call's `item_id` and `call_number`, so retries
//! replay the first delivery's stored `200 OK` body via `super::effect` rather
//! than notifying twice. A refusal drops the claim so a subsequent retry can
//! try again.

use std::sync::Arc;

use af_core::error_code;
use af_validate::Sentences;
#[cfg(feature = "openapi")]
use af_wire::notify::{NOTIFY_DEADLINE, NotifyResponse};
use af_wire::notify::{NotifyPriority, NotifyRequest};
use afd_fleet::run::effect::{Effect, Landing};
use afd_http::envelope::ProblemResponse;
use afd_http::handler::{Refusal, read_strict_body};
use afd_http::request_id::RequestId;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;
use http::StatusCode;
use serde::Serialize;

use super::effect;
use super::schedule::run;
use crate::auth::RunnerIdentity;
use crate::services::{RunPlane as _, RunnerPlane};

const EVENT_FAILED: &str = "runner_notify_failed";
const DETAIL_MALFORMED: &str = "Malformed notification body";
const DETAIL_MESSAGE: &str = "message must be nonempty with no NUL";
const DETAIL_TITLE: &str = "title must hold no NUL";
const STATE_NOT_CONNECTED: &str = "not_connected";
const SENTENCES: Sentences = Sentences::new(&[("title", DETAIL_TITLE)], DETAIL_MESSAGE);

#[cfg(feature = "openapi")]
const DESCRIPTION: &str = const_format::concatcp!(
    "Sends a push notification for the run's workspace through the connected ",
    "Pushover integration. The daemon holds both the platform application token ",
    "and the workspace user key. Delivery times out after ",
    NOTIFY_DEADLINE.as_secs(),
    " seconds. Each call lands once per turn under `item_id` and `call_number`: ",
    "retries replay the stored 200 response without sending twice.",
);

/// Sends one push notification for a proven live run.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_NOTIFICATIONS,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_send_notification",
    summary = "Send a push notification for the workspace",
    description = DESCRIPTION,
    request_body = NotifyRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = NotifyResponse),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 429, description = "Notification monthly allowance exhausted"),
        (status = 502, description = afd_http::openapi::BAD_GATEWAY),
        (status = 503, description = "Notifications are not configured on this deployment"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn handle<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let request: NotifyRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED))?;
    request
        .validate()
        .map_err(|report| Refusal::malformed(SENTENCES.pick(&report)))?;
    let item_id = effect::item_id(&request.item_id)?;
    let standing = services
        .runs()
        .standing(runner.id(), run(&run_id)?, request.fencing_token)
        .await
        .map_err(refused)?;
    let call = afd_fleet::run::effect::asked(&body, &[]);
    let item = Effect {
        item_id: &item_id,
        call_number: request.call_number,
        fencing_token: request.fencing_token,
        tool: effect::NOTIFY,
        call: &call,
        landing: Landing::OncePerTurn,
    };
    let claimed = match effect::claimed(&*services, &standing, item, StatusCode::OK).await? {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    let delivered = services
        .runs()
        .notify(&standing, &request)
        .await
        .map_err(refused)?;
    let recorded = Notified {
        message: delivered.masked_message,
        title: delivered.masked_title,
        priority: delivered.priority,
    };
    let response = Json(delivered.response).into_response();
    effect::landed(claimed, &recorded, Ok(response)).await
}

#[derive(Debug, Serialize)]
struct Notified {
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    priority: NotifyPriority,
}

fn refused(error: afd_fleet::Error) -> Refusal {
    if let Some(failure) = error.notify_failure() {
        let id = RequestId::current();
        let response = if error.code() == error_code::NOTIFY_NOT_CONNECTED {
            ProblemResponse::conflict(error.code(), failure.detail(), id, STATE_NOT_CONNECTED)
        } else {
            ProblemResponse::new(error.code(), failure.detail(), id)
        };
        return response.into_response().into();
    }
    Refusal::at(EVENT_FAILED)(error)
}
