//! A fleet's message thread over HTTP: say something.
//!
//! The write half of `message.rs`, split at the length cap, and the only place
//! in this daemon where a person puts work onto a fleet's stream.
//!
//! # One ledger statement decides the answer
//!
//! The handler reads no fleet and no status of its own. `afd_turns::view::Steer`
//! hands the message to the turn ledger, whose single statement decides
//! ownership, a repeat of the caller's operation id, the fleet's status and
//! the deployment ceiling together. A fleet this workspace does not hold is a
//! 404 before any operation id is read, and a fleet that takes no work is a
//! 409 naming its status.
//!
//! # A repeat is answered even by a fleet that was archived
//!
//! A caller that names its operation and never saw the 202 sends again. If the
//! first send was admitted, the answer is that send's event, even when the
//! fleet was archived since, because the message is already on its
//! way to run. The statement reads the key before it checks the status, and its
//! own insert answers a repeat, so no lookup runs ahead of it
//! (`afd_turns::view::steer`).
//!
//! # The 202 says where the message went
//!
//! `disposition` is `started`, `folded` or `queued`, and a fold names the run
//! it joined. The dispositions counter records a message once, on the call
//! that admitted it: a repeat is the same message answered again.

use af_observability::metrics::label::fleet::SteerPlaced;
use af_observability::verb_span::{SteerStage, VerbClock};
use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_validate::{Sentences, TEXT_TOO_LONG, nul_free};
use af_wire::turn::SteerDisposition;
use af_wire::turn::{SteerAccepted, SteerRequest, TurnKind};
use afd_api_wire::tail::{FrameText, TailFrame};
use afd_turns::view::Steered;
use afd_turns::view::disposition::Placed;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;
use http::StatusCode;

use afd_state::FleetStatus;

use crate::auth::{PersonIdentity, WorkspaceContext};
use crate::handler::Refusal;
use crate::services::{FleetSteering, TenantPlane};

use super::detail::{FleetPath, parse_fleet_id};

/// The scoped event a failed steer is logged under.
const EVENT_STEER: &str = "fleet_steer_failed";

/// The state a reused operation id's 409 names: the id already became a
/// message.
const STATE_ADMITTED: &str = "admitted";

/// The refusal a steer with no body earns.
const DETAIL_BODY_REQUIRED: &str = "request body required";

/// The refusal a body this daemon cannot read earns.
const DETAIL_MALFORMED_JSON: &str = "Request body is not valid JSON";

/// The refusal an empty message earns.
const DETAIL_MESSAGE_EMPTY: &str = "message must not be empty";

/// The refusal a message holding NUL earns.
const DETAIL_MESSAGE_NUL: &str = "message must not contain a NUL character";

/// The refusal an unusable client operation identity earns.
///
/// One sentence names every rule the field can break (both ends of the bound
/// and a NUL inside it), so a caller told only the one it did not break never
/// goes looking at the wrong limit. It also says omitting the field is valid,
/// since the field is optional.
const DETAIL_OPERATION_ID_INVALID: &str = "operation_id, when sent, must be 1 to 2647 bytes with no NUL character; omit it to send without retry protection";

/// A refused steer's sentence by the field its report names.
///
/// The operation id comes FIRST: a caller that sent a bad one and was told its
/// message was empty would go looking at the wrong field. Every message
/// refusal reports the same path, so the table answers the text ceiling's own
/// sentence, and the handler tells an empty message and one holding NUL apart
/// by looking at it.
const SENTENCES: Sentences = Sentences::new(
    &[("operation_id", DETAIL_OPERATION_ID_INVALID)],
    TEXT_TOO_LONG,
);

/// The refusal a fleet this workspace does not hold earns.
const DETAIL_FLEET_NOT_FOUND: &str = "Fleet not found";

/// The refusal a fleet that will not take work earns.
const DETAIL_NOT_ACTIVE: &str = "Fleet is not active";

/// The word a steer's reply carries in `status`.
const STATUS_ACCEPTED: &str = "accepted";

/// `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "post_fleet_message",
    summary = "Post a chat message to a fleet",
    description = concat!(
        "Sends a message and returns its event identifier. Reuse `operation_id` with the ",
        "same message and sender to retry without another run or charge. This remains safe ",
        "after stopping or pausing the fleet.\n\n",
        "Reusing it with different text or sender returns 409 `UZ-AGT-016`. Each person is ",
        "one sender; workspace API keys share one sender. Without `operation_id`, every ",
        "request creates a new message. An image message keeps its own turn when a run is active. ",
        "Invalid images return 400 `UZ-AGT-026`. A text-only model returns 409 `UZ-AGT-027`.",
    ),
    request_body = SteerRequest<'_>,
    params(
        afd_http::openapi::path::Fleet,
    ),
    responses(
        (status = 202, description = afd_http::openapi::ACCEPTED, body = SteerAccepted<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn steer<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    person: PersonIdentity,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    body: Bytes,
) -> Result<Response, Refusal> {
    // After the extractors: authentication is the edge's `auth` timing.
    let mut clock = VerbClock::<SteerStage>::start();
    let fleet = parse_fleet_id(&fleet_id)?;
    clock.agent(fleet.as_str());
    let steer = read_steer(&body)?;
    super::image_input::validate(
        &steer.message,
        &steer.images,
        services.runner_frame_bounds(),
    )
    .await?;
    let actor = actor_for(person.person());
    let mut steer = steer;
    let operation_id = steer.operation_id.take();
    let request_json = stored_payload(&steer)?;
    let (fleet, workspace) = (&fleet, &owned.workspace);
    let steering = services.steering();
    // One ledger statement decides ownership, a repeat, the fleet's status and
    // the ceiling: a foreign fleet is a 404 before any operation id is read, and
    // a retry of a message admitted before the fleet was archived is still answered
    // with its event.
    let appended = steering
        .append(
            fleet,
            workspace,
            &actor,
            &request_json,
            operation_id.as_deref(),
        )
        .await;
    clock.mark(SteerStage::Admit);
    let steered = appended.map_err(refuse_steer)?;
    clock.identify(&steered.turn_id, fleet.as_str());
    announce_admitted(steering, fleet.as_str(), &steered, &actor, &steer.message).await;
    clock.mark(SteerStage::Announce);
    let replayed = steered.replayed();
    Ok(accepted(steered.turn_id, replayed, steered.placed))
}

/// Tells every screen on the fleet the message was accepted, before the 202.
///
/// Once per message: a repeat carries no intake instant, because its first
/// send announced it. Best-effort, like every tail frame — a queue that will
/// not take it is logged by the publisher and the steer is still accepted.
/// The frame carries the message kept to the tail batch; the turn holds it
/// whole.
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

/// The body the ledger stores for a message.
///
/// It deliberately carries NO operation id. That is a transport fact — how the
/// CALLER names its retry — and not something the fleet reads, so putting it in
/// the body would hand every run a field it has no use for and change the bytes
/// a replay re-appends. The ledger holds it where it belongs, as `producer_key`.
fn stored_payload(steer: &SteerRequest<'_>) -> Result<String, Refusal> {
    serde_json::to_string(steer).map_err(|_unencodable| Refusal::malformed(DETAIL_MALFORMED_JSON))
}

/// The 409 a new message meets on a fleet that will not take work.
fn not_runnable(status: FleetStatus) -> Refusal {
    Refusal::conflict(
        error_code::AGENTSFLEET_NOT_ACTIVE,
        DETAIL_NOT_ACTIVE,
        status.as_str(),
    )
}

/// The placement to count for an answer, or none for a repeat. A repeat is the
/// same message answered again and its placement is read afresh from the
/// ledger, so counting it would make one message several.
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

/// The 202 a steer answers with, for a new message or a repeat alike: which of
/// the two it is, and where the message went.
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

/// The refusal a failed steer earns: a fleet this workspace does not hold is a
/// 404, a fleet that takes no work a 409 naming its status, a reused operation
/// id a 409 naming the state the id is in; everything else renders as its plane
/// decided.
fn refuse_steer(error: afd_turns::view::Error) -> Refusal {
    if error.is_fleet_absent() {
        Refusal::coded(error_code::AGENTSFLEET_NOT_FOUND, DETAIL_FLEET_NOT_FOUND)
    } else if let Some(status) = error.not_runnable() {
        not_runnable(status)
    } else if let Some(model) = error.image_model() {
        Refusal::coded_sentence(error.code(), format!("Model {model} cannot receive images"))
    } else if error.is_operation_conflict() {
        Refusal::conflict_at(EVENT_STEER, STATE_ADMITTED)(error)
    } else {
        Refusal::at(EVENT_STEER)(error)
    }
}

/// The actor this credential records, decided by its CLASS.
///
/// Never by whether a subject is present. An `agt_t` api-key resolves to the
/// capabilities of the person who minted it and carries their subject, so a
/// presence test would record every machine-driven wake as that human — worse
/// than recording nobody, because it lets an actor-shaped assertion certify "a
/// person woke this fleet" while automation did.
fn actor_for(person: &afd_auth::principal::Person) -> String {
    use afd_auth::principal::PersonCredential;
    match person.credential() {
        // A terminal credential and a browser session both name their human:
        // the whole point of a user-scoped credential is that a steer from a
        // terminal is attributable to one.
        PersonCredential::SessionToken { .. } | PersonCredential::CliCredential => {
            afd_turns::view::steer_actor(person.subject().as_str())
        }
        PersonCredential::TenantApiKey => afd_turns::view::ACTOR_MACHINE.to_owned(),
    }
}

/// The message a steer carries, or the refusal its body earns.
///
/// # An escaped message is a message, not a malformed body
///
/// `serde` hands back `Cow::Owned` whenever a JSON string carries an escape,
/// so a borrow-only reader would refuse every message containing a newline, a
/// quote or an emoji — which is most of what a person actually types into a
/// chat box. The sibling refusal on the approval note gets away with that
/// because an operator's note is a short justification; a steer is prose. So
/// this hands back the `Cow` and the caller re-serializes it, which is also
/// what makes the escaping on the way OUT the same library's problem rather
/// than a format string's.
fn read_steer(body: &Bytes) -> Result<SteerRequest<'_>, Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    let request: SteerRequest<'_> = afd_http::handler::read_body(body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_JSON))?;
    if let Err(report) = request.validate() {
        // Four sentences read back off one report, because they are four
        // different mistakes to whoever has to fix them. The NUL rule is asked
        // of the rule itself, so the two cannot disagree.
        let picked = SENTENCES.pick(&report);
        let message = &request.message;
        return Err(if picked != TEXT_TOO_LONG {
            Refusal::malformed(picked)
        } else if message.is_empty() {
            Refusal::malformed(DETAIL_MESSAGE_EMPTY)
        } else if nul_free(message, &()).is_err() {
            Refusal::malformed(DETAIL_MESSAGE_NUL)
        } else {
            Refusal::input_too_long()
        });
    }
    Ok(request)
}

#[cfg(test)]
mod tests;
