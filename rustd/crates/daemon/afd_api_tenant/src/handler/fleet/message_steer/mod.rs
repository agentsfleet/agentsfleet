//! A fleet's message thread over HTTP: say something (JSON or `multipart/form-data`).
//!
//! Accepts plain text JSON or a `multipart/form-data` request carrying a leading
//! `request` part (requiring a `UUIDv7` `operation_id`) followed by `file` parts up
//! to 20 MiB each, stored sequentially before the turn is admitted.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::{error_code, id::Uuid7};
use af_observability::metrics::label::fleet::SteerPlaced;
use af_observability::verb_span::{SteerStage, VerbClock};
use af_validate::{Sentences, TEXT_TOO_LONG, nul_free};
use af_wire::turn::{SteerAccepted, SteerDisposition, SteerRequest, TurnKind};
use afd_api_wire::tail::{FrameText, TailFrame};
use afd_fleet::upload::{StoreUploadInput, UploadConflictKind, Uploads};
use afd_http::handler::{Refusal, fleet_refusal, multipart};
use afd_state::FleetStatus;
use afd_turns::view::Steered;
use afd_turns::view::disposition::Placed;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;
use http::StatusCode;

use crate::auth::{PersonIdentity, WorkspaceContext};
use crate::services::{FleetSteering, TenantPlane, WorkspaceFleets as _};

use super::detail::{FleetPath, parse_fleet_id};

const EVENT_STEER: &str = "fleet_steer_failed";
const EVENT_UPLOAD_STEER: &str = "fleet_steer_upload_failed";
const STATE_ADMITTED: &str = "admitted";
const DETAIL_BODY_REQUIRED: &str = "request body required";
const DETAIL_MALFORMED_JSON: &str = "Request body is not valid JSON";
const DETAIL_MESSAGE_EMPTY: &str = "message must not be empty";
const DETAIL_MESSAGE_NUL: &str = "message must not contain a NUL character";
const DETAIL_MULTIPART_OP_ID: &str = "Multipart messages require a UUIDv7 operation_id";
const DETAIL_OPERATION_ID_INVALID: &str = "operation_id, when sent, must be 1 to 2647 bytes with no NUL character; omit it to send without retry protection";
const DETAIL_FLEET_NOT_FOUND: &str = "Fleet not found";
const DETAIL_NOT_ACTIVE: &str = "Fleet is not active";
const STATUS_ACCEPTED: &str = "accepted";

const SENTENCES: Sentences = Sentences::new(
    &[("operation_id", DETAIL_OPERATION_ID_INVALID)],
    TEXT_TOO_LONG,
);

/// `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "post_fleet_message",
    summary = "Post a chat message to a fleet",
    description = concat!(
        "Sends a message from JSON or `multipart/form-data` and returns its event identifier. ",
        "Multipart requests carry a leading `request` JSON part (with UUIDv7 `operation_id`) ",
        "followed by `file` parts up to 20 MiB each; `message` may be empty when files are attached. ",
        "Reuse `operation_id` with the same message, files, and sender to retry without another run ",
        "or charge. Reusing it with different text, files, or sender returns 409 `UZ-AGT-016`. ",
        "A turn carrying files keeps its own turn when a run is active. ",
        "Files require object storage; deployments without it return 503 `UZ-AGT-028`.",
    ),
    request_body(content(
        (SteerRequest<'_> = "application/json"),
        (af_wire::turn::SteerMultipart = "multipart/form-data"),
    )),
    params(afd_http::openapi::path::Fleet),
    responses(
        (status = 202, description = afd_http::openapi::ACCEPTED, body = SteerAccepted<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 503, description = "Upload storage unavailable (`UZ-AGT-028`) or datastore unavailable"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn steer<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    person: PersonIdentity,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    request: Request,
) -> Result<Response, Refusal> {
    if request.headers().contains_key("idempotency-key") {
        return Err(Refusal::malformed(
            "Send operation_id in the request body instead of an Idempotency-Key header",
        ));
    }
    let mut clock = VerbClock::<SteerStage>::start();
    let fleet = parse_fleet_id(&fleet_id)?;
    clock.agent(fleet.as_str());
    let (message, operation_id, upload_ids) = if multipart::is_multipart(request.headers()) {
        read_multipart_message(services.as_ref(), &owned.workspace, &fleet, request).await?
    } else {
        let body =
            multipart::read_bounded_body(request.into_body(), af_wire::protocol::MESSAGE_BYTES_MAX)
                .await?;
        let parsed = read_steer(&body)?;
        (
            parsed.message.into_owned(),
            parsed.operation_id.map(Cow::into_owned),
            Vec::new(),
        )
    };
    let actor = actor_for(person.person());
    let request_json = stored_payload(&message, &upload_ids)?;
    let steering = services.steering();
    let appended = steering
        .append(
            &fleet,
            &owned.workspace,
            &actor,
            &request_json,
            operation_id.as_deref(),
        )
        .await;
    clock.mark(SteerStage::Admit);
    let steered = appended.map_err(refuse_steer)?;
    clock.identify(&steered.turn_id, fleet.as_str());
    announce_admitted(steering, fleet.as_str(), &steered, &actor, &message).await;
    clock.mark(SteerStage::Announce);
    let replayed = steered.replayed();
    Ok(accepted(steered.turn_id, replayed, steered.placed))
}

async fn read_multipart_message<D: TenantPlane>(
    services: &D,
    workspace: &Uuid7,
    fleet: &Uuid7,
    request: Request,
) -> Result<(String, Option<String>, Vec<Uuid7>), Refusal> {
    // Scope-check fleet ownership and active status BEFORE reading a single byte
    // of the multipart body so archived/deleted fleets never orphan R2 uploads.
    let found = services
        .fleets()
        .ingress_status(workspace, fleet)
        .await
        .map_err(fleet_refusal)?;
    match found {
        None => {
            return Err(Refusal::coded(
                error_code::AGENTSFLEET_NOT_FOUND,
                DETAIL_FLEET_NOT_FOUND,
            ));
        }
        Some(status) if status != FleetStatus::Active => return Err(not_runnable(status)),
        Some(_) => {}
    }
    let ((message, operation), mut form) =
        multipart::open_multipart(request, read_multipart_request).await?;
    let mut upload_ids = Vec::new();
    let mut index = 0_usize;
    while let Some(part) = multipart::next_file_part(&mut form, || {
        ensure_storage_ready(services.uploads(), workspace, fleet)
    })
    .await?
    {
        let id = store_steer_part(
            services.uploads(),
            workspace,
            fleet,
            &operation,
            index,
            part,
        )
        .await?;
        upload_ids.push(id);
        index += 1;
    }
    if message.is_empty() && upload_ids.is_empty() {
        return Err(Refusal::malformed(DETAIL_MESSAGE_EMPTY));
    }
    Ok((message, Some(operation.to_string()), upload_ids))
}

fn ensure_storage_ready(
    uploads: &Uploads,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<(), Refusal> {
    if uploads.is_configured() {
        Ok(())
    } else {
        uploads.log_storage_unavailable(workspace, Some(fleet));
        Err(Refusal::coded(
            error_code::UPLOAD_STORAGE_UNAVAILABLE,
            afd_fleet::error::detail::DETAIL_UPLOAD_STORAGE_UNAVAILABLE,
        ))
    }
}

async fn store_steer_part(
    uploads: &Uploads,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    operation_id: &Uuid7,
    part_index: usize,
    part: multipart::UploadedPart,
) -> Result<Uuid7, Refusal> {
    uploads
        .store_part(StoreUploadInput {
            workspace_id: workspace_id.clone(),
            fleet_id: fleet_id.clone(),
            operation_id: operation_id.clone(),
            part_index,
            conflict_kind: UploadConflictKind::Message,
            name: part.name,
            declared_media_type: part.declared_media_type,
            bytes: part.bytes,
        })
        .await
        .map(|stored| stored.id)
        .map_err(|error| {
            if error.code() == error_code::AGENTSFLEET_OPERATION_CONFLICT {
                Refusal::conflict_at(EVENT_UPLOAD_STEER, STATE_ADMITTED)(error)
            } else {
                Refusal::at(EVENT_UPLOAD_STEER)(error)
            }
        })
}

async fn announce_admitted(
    steering: &impl FleetSteering,
    fleet: &str,
    steered: &Steered,
    actor: &str,
    message: &str,
) {
    let Some(created_at) = steered.admitted_at else {
        return;
    };
    let message = FrameText::within(message, afd_bus::TAIL_BATCH_BYTES);
    let frame = TailFrame::TurnAdmitted {
        turn_id: Cow::Borrowed(&steered.turn_id),
        actor: Cow::Borrowed(actor),
        event_type: Cow::Borrowed(TurnKind::Chat.as_str()),
        message: Cow::Borrowed(message.text),
        message_trimmed: message.trimmed,
        created_at,
    };
    steering.announce(fleet, &frame).await;
}

fn stored_payload(message: &str, uploads: &[Uuid7]) -> Result<String, Refusal> {
    let value = if uploads.is_empty() {
        serde_json::json!({ "message": message })
    } else {
        serde_json::json!({ "message": message, "uploads": uploads })
    };
    serde_json::to_string(&value).map_err(|_unencodable| Refusal::malformed(DETAIL_MALFORMED_JSON))
}

fn not_runnable(status: FleetStatus) -> Refusal {
    Refusal::conflict(
        error_code::AGENTSFLEET_NOT_ACTIVE,
        DETAIL_NOT_ACTIVE,
        status.as_str(),
    )
}

const fn counted(replayed: bool, disposition: SteerDisposition) -> Option<SteerPlaced> {
    if replayed {
        return None;
    }
    Some(match disposition {
        SteerDisposition::Started => SteerPlaced::Started,
        SteerDisposition::Folded => SteerPlaced::Folded,
        SteerDisposition::Queued => SteerPlaced::Queued,
    })
}

fn accepted(turn_id: String, replayed: bool, placed: Placed) -> Response {
    if let Some(counted) = counted(replayed, placed.disposition) {
        af_observability::producers::fleet::fold::disposition(counted);
    }
    (
        StatusCode::ACCEPTED,
        Json(SteerAccepted {
            status: Cow::Borrowed(STATUS_ACCEPTED),
            turn_id: Cow::Owned(turn_id),
            replayed,
            disposition: placed.disposition,
            folded_into_turn_id: placed.folded_into_turn_id.map(Cow::Owned),
        }),
    )
        .into_response()
}

fn refuse_steer(error: afd_turns::view::Error) -> Refusal {
    if error.is_fleet_absent() {
        Refusal::coded(error_code::AGENTSFLEET_NOT_FOUND, DETAIL_FLEET_NOT_FOUND)
    } else if let Some(status) = error.not_runnable() {
        not_runnable(status)
    } else if error.is_operation_conflict() {
        Refusal::conflict_at(EVENT_STEER, STATE_ADMITTED)(error)
    } else {
        Refusal::at(EVENT_STEER)(error)
    }
}

fn actor_for(person: &afd_auth::principal::Person) -> String {
    use afd_auth::principal::PersonCredential;
    match person.credential() {
        PersonCredential::SessionToken { .. } | PersonCredential::CliSession => {
            afd_turns::view::steer_actor(person.subject().as_str())
        }
        PersonCredential::TenantApiKey => afd_turns::view::ACTOR_MACHINE.to_owned(),
    }
}

fn validate_steer_fields(request: &SteerRequest<'_>) -> Result<(), Refusal> {
    if let Err(report) = request.validate() {
        let picked = SENTENCES.pick(&report);
        let message = &request.message;
        return Err(if picked != TEXT_TOO_LONG {
            Refusal::malformed(picked)
        } else if nul_free(message, &()).is_err() {
            Refusal::malformed(DETAIL_MESSAGE_NUL)
        } else {
            Refusal::input_too_long()
        });
    }
    Ok(())
}

fn read_steer(body: &Bytes) -> Result<SteerRequest<'_>, Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    let request: SteerRequest<'_> = afd_http::handler::read_body(body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_JSON))?;
    validate_steer_fields(&request)?;
    if request.message.is_empty() {
        return Err(Refusal::malformed(DETAIL_MESSAGE_EMPTY));
    }
    Ok(request)
}

fn read_multipart_request(body: &[u8]) -> Result<(String, Uuid7), Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    let request: SteerRequest<'_> = afd_http::handler::read_body(body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_JSON))?;
    validate_steer_fields(&request)?;
    let operation = request
        .operation_id
        .as_deref()
        .and_then(|raw| Uuid7::parse(raw).ok())
        .ok_or_else(|| Refusal::malformed(DETAIL_MULTIPART_OP_ID))?;
    Ok((request.message.into_owned(), operation))
}

#[cfg(test)]
mod tests;
