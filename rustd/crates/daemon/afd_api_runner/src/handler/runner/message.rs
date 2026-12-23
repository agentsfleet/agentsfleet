//! `POST /v1/runners/me/runs/{run_id}/messages` — a fleet saying one line
//! to the thread it was asked from, or proactively to a Slack channel.
//!
//! The run plane proves the run, finds the event's thread (or verifies Slack
//! is connected for a proactive channel), counts the line and masks the
//! fleet's secret values (`afd_fleet::run::message`); the outbound poster then
//! posts it under the marker its call's number names, retried as an answer is
//! (`afd_outbound::interim`). Proactive Slack channel targets are resolved
//! against `users.conversations` before opening the effect hold so no database
//! transaction rides the Slack HTTP call, and lookup plus delivery share one
//! [`MESSAGE_DELIVERY_DEADLINE`] budget.

use std::sync::Arc;
use std::time::Duration;

use af_core::error_code;
use af_validate::PathTable;
use af_wire::message_verb::{MESSAGE_DELIVERY_DEADLINE, MessagePosted, MessageRequest};
use afd_connector::slack::ChannelTarget;
use afd_fleet::run::effect::{Effect, Landing};
use afd_fleet::run::refusal::FleetRefusal;
use afd_http::handler::{Refusal, read_strict_body};
use afd_outbound::Interim;
use afd_outbound::interim::ChannelResolveFailure;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;
use serde::Serialize;

use super::effect;
use super::schedule::run;
use crate::auth::RunnerIdentity;
use crate::services::{RunPlane as _, RunnerPlane};

/// The scoped event a message that failed is logged under.
const EVENT_FAILED: &str = "runner_message_failed";

/// The refusal a body this verb cannot read earns.
const DETAIL_MALFORMED: &str = "Malformed message body";

/// The refusal a text that is empty or holds NUL earns.
const DETAIL_TEXT: &str = "text must be nonempty with no NUL";

/// Field classification for `garde` validation failures on [`MessageRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MessageInvalid {
    Channel,
    Text,
}

/// Maps `garde` report paths onto typed invalid-field variants.
const INVALID_FIELDS: PathTable<MessageInvalid> = PathTable::new(
    &[("channel", MessageInvalid::Channel)],
    MessageInvalid::Text,
);

/// The `current_state` an event with no thread names.
const STATE_NO_THREAD: &str = "no_thread";
/// The `current_state` when the Slack app has not been invited to the channel.
const STATE_CHANNEL_NOT_JOINED: &str = "channel_not_joined";
/// The `current_state` when Slack lacks `channels:read`/`groups:read`.
const STATE_SLACK_RECONNECT_REQUIRED: &str = "slack_reconnect_required";
/// The `current_state` when Slack is not connected in the workspace.
const STATE_PROVIDER_NOT_CONNECTED: &str = "provider_not_connected";
/// The `current_state` when the run fencing token has been superseded.
const STATE_SUPERSEDED: &str = "superseded";

/// A post that outlasted [`MESSAGE_DELIVERY_DEADLINE`], answered undelivered.
const EVENT_DEADLINE: &str = "runner_message_deadline";

/// What [`handle`] documents, its deadline spelled from its constant.
#[cfg(feature = "openapi")]
const DESCRIPTION: &str = const_format::concatcp!(
    "Posts to the event's original thread, or proactively to a Slack channel when `channel` ",
    "is supplied, with secrets masked. The server holds the channel credential. Events without ",
    "a thread (and no `channel`) return 409 `UZ-RUN-019` with `current_state`. Invalid channel ",
    "targets return 400 `UZ-AGT-032`; disconnected Slack returns 409 `UZ-AGT-023`; uninvited ",
    "channels return 409 `UZ-AGT-031`; tokens lacking channel-read scopes return 409 ",
    "`UZ-AGT-033`; and unreachable Slack lookups return 502 `UZ-CONN-003`. `delivered` is false ",
    "when the channel refuses the message or retries fail within ",
    MESSAGE_DELIVERY_DEADLINE.as_secs(),
    " seconds (shared across lookup and post). Each call posts once: a request repeating its ",
    "`item_id` and `call_number` returns the first request's answer and posts nothing.",
);

/// Posts one line to the event's thread or to an invited Slack channel.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_MESSAGES,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_post_message",
    summary = "Post a message to the event's thread",
    description = DESCRIPTION,
    request_body = MessageRequest<'_>,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = MessagePosted),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 502, description = afd_http::openapi::BAD_GATEWAY),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn handle<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let request = parse_request(&body)?;
    let target = parse_channel(&request)?;
    let item_id = effect::item_id(&request.item_id)?;
    let standing = services
        .runs()
        .standing(runner.id(), run(&run_id)?, request.fencing_token)
        .await
        .map_err(refused)?;
    let call = afd_fleet::run::effect::asked(&body, &[]);
    let item = message_effect(&request, &item_id, &call);
    if let Some(replayed) = effect::replayed(&*services, &standing, item, StatusCode::OK).await? {
        return Ok(replayed);
    }
    deliver_message(
        &*services,
        runner.id(),
        &run_id,
        &standing,
        &request,
        target.as_ref(),
        item,
    )
    .await
}

async fn deliver_message<D: RunnerPlane>(
    services: &D,
    runner_id: &af_core::id::Uuid7,
    run_id: &str,
    standing: &afd_fleet::run::Standing,
    request: &MessageRequest<'_>,
    target: Option<&ChannelTarget>,
    item: Effect<'_>,
) -> Result<Response, Refusal> {
    let deadline = tokio::time::Instant::now() + MESSAGE_DELIVERY_DEADLINE;
    // Authorize and check fleet access restrictions before touching the
    // workspace Slack bot token or calling Slack channel lookup APIs.
    let mut interim = services
        .runs()
        .message(runner_id, standing.run_id.clone(), request, target)
        .await
        .map_err(refused)?;
    let resolved_channel =
        resolve_destination(services, &standing.workspace_id, target, deadline).await?;
    let claimed = match effect::claimed(services, standing, item, StatusCode::OK).await? {
        Ok(claimed) => claimed,
        Err(replayed) => return Ok(replayed),
    };
    if let Some(channel_id) = resolved_channel {
        interim.destination = channel_id;
    }
    let said = Said {
        text: interim.text.clone(),
    };
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    let posted = post(services, run_id, interim, remaining).await;
    effect::landed(claimed, &said, Ok(posted)).await
}

fn message_effect<'a>(
    request: &MessageRequest<'_>,
    item_id: &'a af_core::id::Uuid7,
    call: &'a str,
) -> Effect<'a> {
    Effect {
        item_id,
        call_number: request.call_number,
        fencing_token: request.fencing_token,
        tool: effect::MESSAGE,
        call,
        landing: Landing::OncePerTurn,
    }
}

fn parse_request(body: &Bytes) -> Result<garde::Valid<MessageRequest<'_>>, Refusal> {
    let request: MessageRequest<'_> =
        read_strict_body(body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED))?;
    garde::Unvalidated::new(request)
        .validate()
        .map_err(|report| match INVALID_FIELDS.pick(&report) {
            MessageInvalid::Channel => refused(FleetRefusal::ChannelInvalid.into()),
            MessageInvalid::Text => Refusal::malformed(DETAIL_TEXT),
        })
}

fn parse_channel(
    request: &garde::Valid<MessageRequest<'_>>,
) -> Result<Option<ChannelTarget>, Refusal> {
    request
        .channel
        .as_deref()
        .map(ChannelTarget::parse)
        .transpose()
        .map_err(|_invalid| refused(FleetRefusal::ChannelInvalid.into()))
}

async fn resolve_destination<D: RunnerPlane>(
    services: &D,
    workspace_id: &af_core::id::Uuid7,
    target: Option<&ChannelTarget>,
    deadline: tokio::time::Instant,
) -> Result<Option<String>, Refusal> {
    let Some(channel) = target else {
        return Ok(None);
    };
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    services
        .interjector()
        .resolve_slack_channel(workspace_id, channel, remaining)
        .await
        .map(Some)
        .map_err(channel_refused)
}

fn channel_refused(failure: ChannelResolveFailure) -> Refusal {
    let reason = match failure {
        ChannelResolveFailure::NotConnected => FleetRefusal::ProviderNotConnected,
        ChannelResolveFailure::NotInChannel => FleetRefusal::ChannelNotJoined,
        ChannelResolveFailure::ReconnectRequired => FleetRefusal::SlackReconnectRequired,
        ChannelResolveFailure::Unavailable => FleetRefusal::ChannelLookupUnavailable,
    };
    refused(reason.into())
}

/// What a message's item keeps of it: the line as posted, secrets masked.
#[derive(Debug, Serialize)]
struct Said {
    text: String,
}

/// Posts `interim`, answering undelivered once the remaining delivery budget
/// passes.
async fn post<D: RunnerPlane>(
    services: &D,
    run_id: &str,
    interim: Interim,
    budget: Duration,
) -> Response {
    let part = interim.part;
    let posting = services.interjector().interject(interim);
    let delivered = tokio::time::timeout(budget, posting)
        .await
        .unwrap_or_else(|_elapsed| {
            // Hoisted: see the `tracing` note in the workspace Cargo.toml.
            let error_code = error_code::CONNECTOR_VENDOR_DEADLINE.as_str();
            tracing::warn!(error_code, run_id, part, event = EVENT_DEADLINE);
            false
        });
    Json(MessagePosted { delivered }).into_response()
}

/// The state a refused message is in, when the refusal is a 409 conflict.
fn conflict_state(error: &afd_fleet::Error) -> Option<&'static str> {
    let code = error.code();
    if code == error_code::MESSAGE_NO_CHANNEL {
        Some(STATE_NO_THREAD)
    } else if code == error_code::FLEET_CHANNEL_NOT_JOINED {
        Some(STATE_CHANNEL_NOT_JOINED)
    } else if code == error_code::FLEET_SLACK_RECONNECT_REQUIRED {
        Some(STATE_SLACK_RECONNECT_REQUIRED)
    } else if code == error_code::FLEET_PROVIDER_NOT_CONNECTED {
        Some(STATE_PROVIDER_NOT_CONNECTED)
    } else if code == error_code::RUN_STALE_FENCING_TOKEN {
        Some(STATE_SUPERSEDED)
    } else {
        None
    }
}

/// A message the run plane refused, as the runner reads it: every 409 names
/// the state that forbade it.
fn refused(error: afd_fleet::Error) -> Refusal {
    Refusal::conflict_or_at(EVENT_FAILED, conflict_state)(error)
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
