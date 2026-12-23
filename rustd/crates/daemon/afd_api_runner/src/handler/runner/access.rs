//! `POST /v1/runners/me/runs/{run_id}/access` — a running fleet asking to
//! restore access to a restricted workspace app, secret, or MCP server.
//!
//! Workspace apps, host-bound secrets, and enabled MCP servers are inherited
//! automatically without approval cards. Calling this verb on an unrestricted
//! resource answers `200` `covered`; calling it on a restricted resource raises
//! at most one human `access_restore` card (`201` `raised` or `200` `pending`),
//! and the run ends waiting for a human decision.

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

const EVENT_FAILED: &str = "runner_access_failed";
const DETAIL_MALFORMED: &str = "Malformed access body";
const DETAIL_NAME: &str = "provide one workspace secret, connected app, or MCP server name";

const STATE_DAEMON_MANAGED: &str = "daemon_managed_integration";
const STATE_PROVIDER_NOT_CONNECTED: &str = "provider_not_connected";
const STATE_SUPERSEDED: &str = "superseded";

/// Asks to restore access to a restricted workspace app, secret, or MCP server.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_ACCESS,
    tag = afd_http::openapi::tag::ACCESS,
    operation_id = "runner_request_access",
    summary = "Ask to restore restricted access for a fleet",
    description = concat!(
        "Checks whether `name` (a workspace secret, connected app, or enabled MCP server) ",
        "is restricted on the assigned fleet. If unrestricted, answers 200 with state `covered`. ",
        "If restricted, raises one human `access_restore` approval card (201 `raised`) or ",
        "returns the already-open card (200 `pending`), and the run waits for Approve or Deny. ",
        "A nonexistent name answers `UZ-AGT-022`; an unconnected provider answers `UZ-AGT-023`.",
    ),
    request_body = AccessRequestSchema,
    params(afd_http::openapi::path::Run),
    responses(
        (status = 201, description = "An access-restore approval card was raised", body = AccessRequested<'_>),
        (status = 200, description = "Already accessible (`covered`) or a restore card is already open (`pending`)", body = AccessRequested<'_>),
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
    let (status, body) = answered(&asked.requested);
    Ok((status, Json(body)).into_response())
}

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

fn answered(requested: &Requested) -> (StatusCode, AccessRequested<'static>) {
    let (status, outcome, restriction, gate) = match requested {
        Requested::Raised {
            restriction, gate, ..
        } => (
            StatusCode::CREATED,
            AccessOutcome::Raised,
            Some(restriction),
            Some(gate),
        ),
        Requested::Pending { restriction, gate } => (
            StatusCode::OK,
            AccessOutcome::Pending,
            Some(restriction),
            gate.as_ref(),
        ),
        Requested::Covered => (StatusCode::OK, AccessOutcome::Covered, None, None),
    };
    (
        status,
        AccessRequested {
            state: outcome,
            restriction_id: restriction.map(|id| Cow::Owned(id.to_string())),
            gate_id: gate.map(|gate| Cow::Owned(gate.to_string())),
        },
    )
}

#[cfg(test)]
mod tests {
    use af_core::id::Uuid7;
    use af_wire::access_verb::AccessOutcome;
    use afd_approval::Requested;
    use http::StatusCode;

    use super::answered;

    #[test]
    fn raised_is_created_while_pending_and_covered_are_ok() -> Result<(), af_core::error::Error> {
        let restriction = Uuid7::parse("019a0000-0000-7000-8000-0000000000a1")?;
        let gate = Uuid7::parse("019a0000-0000-7000-8000-0000000000b1")?;
        let action = Uuid7::parse("019a0000-0000-7000-8000-0000000000c1")?;
        let raised = Requested::Raised {
            restriction: restriction.clone(),
            gate: gate.clone(),
            action,
        };

        let (status, body) = answered(&raised);
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body.state, AccessOutcome::Raised);
        assert_eq!(body.restriction_id.as_deref(), Some(restriction.as_str()));
        assert_eq!(body.gate_id.as_deref(), Some(gate.as_str()));

        let pending = Requested::Pending {
            restriction: restriction.clone(),
            gate: Some(gate.clone()),
        };
        let (status, body) = answered(&pending);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.state, AccessOutcome::Pending);
        assert_eq!(body.restriction_id.as_deref(), Some(restriction.as_str()));
        assert_eq!(body.gate_id.as_deref(), Some(gate.as_str()));

        let (status, body) = answered(&Requested::Covered);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.state, AccessOutcome::Covered);
        assert_eq!(body.restriction_id, None);
        assert_eq!(body.gate_id, None);
        Ok(())
    }
}
