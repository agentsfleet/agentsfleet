//! `POST /v1/runners/me/runs/{run_id}/access` — a running fleet asking for a
//! host, secret or integration.
//!
//! The fleet is the run's, proved from the path and the body's fence; nothing
//! in the body names a fleet. A request the fleet's approved grant already
//! covers answers 200 at once. For a connected integration, the workspace's
//! connection approves the card and answers 201 `approved`. That holds on a
//! turn no fleet started, for a grant no person revoked. The run ends waiting
//! and resumes at once with the access. Any other sets the grant pending and
//! raises the card a person answers, carrying the run's turn, and answers 201
//! `raised`; the run then ends waiting, as a question's does. A card already
//! open for the name answers 200 and raises none beside it. A retry the
//! connection completes answers 201 `approved` again, whether its card was open
//! or already approved.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_observability::{AccessChange, FleetStep, Telemetry};
use af_wire::access_verb::{AccessOutcome, AccessRequest, AccessRequested};
use afd_approval::Requested;
use afd_fleet::run::access::AccessAsked;
use afd_http::handler::{Refusal, read_strict_body};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

#[cfg(feature = "openapi")]
use super::access_schema::AccessRequestSchema;
use super::schedule::run;
use crate::auth::RunnerIdentity;
use crate::services::{RunPlane as _, RunnerPlane};

/// The scoped event a refused or failed request is logged under.
const EVENT_FAILED: &str = "runner_access_failed";

/// The refusal a body this verb cannot read earns.
const DETAIL_MALFORMED: &str = "Malformed access body";

/// The refusal a name outside its bound earns.
const DETAIL_NAME: &str =
    "provide one credential name or one bare DNS hostname with matching evidence";

/// The `current_state` when an integration is daemon-managed (`UZ-AGT-030`).
const STATE_DAEMON_MANAGED: &str = "daemon_managed_integration";
/// The `current_state` when a workspace has not connected the integration (`UZ-AGT-023`).
const STATE_PROVIDER_NOT_CONNECTED: &str = "provider_not_connected";
/// The `current_state` when the run fencing token has been superseded.
const STATE_SUPERSEDED: &str = "superseded";

/// Asks for a host, secret or integration on behalf of the run.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_ACCESS,
    tag = afd_http::openapi::tag::INTEGRATION_GRANTS,
    operation_id = "runner_request_access",
    summary = "Ask for a host, secret or integration",
    description = concat!(
        "Asks for `name` for the assigned fleet: a workspace secret or a connected ",
        "integration. An alternative `host` asks for a DNS hostname for web access. ",
        "`github` names its `scope`. A request the fleet's approved grant already covers ",
        "answers 200 with no card. For a connected integration, the workspace's connection ",
        "approves the card and answers 201 with state `approved`. That holds on a turn no fleet ",
        "started, for a grant no person revoked. The run then ends waiting and resumes with the ",
        "access. ",
        "Any other raises a card carrying the run's turn and answers 201 with state `raised`; ",
        "the run then ends waiting for a person's answer. A card already open for the name ",
        "answers 200. A retry the connection completes answers 201 `approved` again. ",
        "A name the workspace lacks answers `UZ-AGT-022`, an integration it has ",
        "not connected `UZ-AGT-023`, and a daemon-managed integration that posts ",
        "without a runner credential `UZ-AGT-030`.",
    ),
    request_body = AccessRequestSchema,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 201, description = "A card was raised, or the workspace's connection approved the request", body = AccessRequested<'_>),
        (status = 200, description = "Covered, or a card is already open", body = AccessRequested<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn request<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let request: AccessRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED))?;
    let request = garde::Unvalidated::new(request)
        .validate()
        .map_err(|_invalid| Refusal::malformed(DETAIL_NAME))?;
    let asked = services
        .runs()
        .request_access(runner.id(), run(&run_id)?, &request, services.now())
        .await
        .map_err(Refusal::conflict_or_at(EVENT_FAILED, conflict_state))?;
    report(&*services, &asked);
    let (status, body) = answered(&asked.requested, asked.approved_by_connection);
    Ok((status, Json(body)).into_response())
}

/// The state a refused access request names on every 409 conflict.
fn conflict_state(error: &afd_fleet::Error) -> Option<&'static str> {
    let code = error.code();
    if code == error_code::FLEET_ACCESS_DAEMON_MANAGED {
        Some(STATE_DAEMON_MANAGED)
    } else if code == error_code::FLEET_PROVIDER_NOT_CONNECTED {
        Some(STATE_PROVIDER_NOT_CONNECTED)
    } else if code == error_code::RUN_STALE_FENCING_TOKEN {
        Some(STATE_SUPERSEDED)
    } else {
        None
    }
}

/// Reports a raised card as the fleet's request, after its commit; a covered
/// or already-pending request changed nothing.
fn report<D: RunnerPlane>(services: &D, asked: &AccessAsked) {
    if matches!(asked.requested, Requested::Raised { .. }) {
        services.analytics().report(&Telemetry::Fleet {
            actor: None,
            step: FleetStep::AccessChanged {
                fleet_id: asked.fleet.clone(),
                kind: asked.kind.as_str(),
                change: AccessChange::Requested,
            },
        });
    }
}

/// 201 with the card when one was raised (or immediately approved by the
/// workspace's connection); 200 otherwise.
fn answered(
    requested: &Requested,
    approved_by_connection: bool,
) -> (StatusCode, AccessRequested<'static>) {
    let (status, outcome, gate) = match requested {
        Requested::Raised { gate, .. }
        | Requested::Pending {
            gate: Some(gate), ..
        } if approved_by_connection => (StatusCode::CREATED, AccessOutcome::Approved, Some(gate)),
        Requested::Covered {
            approved_on_turn: Some(approval),
            ..
        } if approved_by_connection => (
            StatusCode::CREATED,
            AccessOutcome::Approved,
            Some(&approval.gate),
        ),
        Requested::Raised { gate, .. } => (StatusCode::CREATED, AccessOutcome::Raised, Some(gate)),
        Requested::Pending { gate, .. } => (StatusCode::OK, AccessOutcome::Pending, gate.as_ref()),
        Requested::Covered { .. } => (StatusCode::OK, AccessOutcome::Covered, None),
    };
    (
        status,
        AccessRequested {
            state: outcome,
            grant_id: Cow::Owned(requested.grant().to_string()),
            gate_id: gate.map(|gate| Cow::Owned(gate.to_string())),
        },
    )
}

#[cfg(test)]
mod tests {
    use af_core::id::Uuid7;
    use af_wire::access_verb::AccessOutcome;
    use afd_approval::{Requested, TurnApproval};
    use http::StatusCode;

    use super::answered;

    #[test]
    fn a_raised_card_is_created_and_a_covered_or_open_one_is_not()
    -> Result<(), af_core::error::Error> {
        let grant = Uuid7::parse("019a0000-0000-7000-8000-0000000000a1")?;
        let gate = Uuid7::parse("019a0000-0000-7000-8000-0000000000b1")?;
        let action = Uuid7::parse("019a0000-0000-7000-8000-0000000000c1")?;
        let raised = Requested::Raised {
            grant: grant.clone(),
            gate: gate.clone(),
            action: action.clone(),
            reopened_revoked: false,
        };

        let (status, body) = answered(&raised, false);
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body.state, AccessOutcome::Raised);
        assert_eq!(body.grant_id, grant.as_str());
        assert_eq!(body.gate_id.as_deref(), Some(gate.as_str()));

        let (status, body) = answered(&raised, true);
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body.state, AccessOutcome::Approved);
        assert_eq!(body.gate_id.as_deref(), Some(gate.as_str()));

        let pending = Requested::Pending {
            grant: grant.clone(),
            gate: Some(gate.clone()),
            retry_action: Some(action.clone()),
        };
        let (status, body) = answered(&pending, false);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.state, AccessOutcome::Pending);
        assert_eq!(body.gate_id.as_deref(), Some(gate.as_str()));

        let (status, body) = answered(&pending, true);
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body.state, AccessOutcome::Approved);
        assert_eq!(body.gate_id.as_deref(), Some(gate.as_str()));

        let (status, body) = answered(
            &Requested::Covered {
                grant: grant.clone(),
                approved_on_turn: Some(TurnApproval {
                    gate: gate.clone(),
                    action,
                }),
            },
            true,
        );
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body.state, AccessOutcome::Approved);
        assert_eq!(body.gate_id.as_deref(), Some(gate.as_str()));

        let (status, body) = answered(
            &Requested::Covered {
                grant,
                approved_on_turn: None,
            },
            false,
        );
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.state, AccessOutcome::Covered);
        assert_eq!(body.gate_id, None);
        Ok(())
    }
}
