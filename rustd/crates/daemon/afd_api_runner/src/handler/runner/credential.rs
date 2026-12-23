//! `POST /v1/runners/me/credentials/mint` — a credential, at the moment a tool
//! needs one.
//!
//! # The body names no workspace, and that is the design
//!
//! A sandboxed child asks its runner for a token mid-run, and the runner
//! forwards the ask here. The child is the least trusted thing in the system —
//! it reads whatever a webhook payload said — so the request carries a
//! `run_id` and an integration name and nothing else. Which workspace's vault
//! is opened is resolved SERVER-SIDE from that run, scoped to the presenting
//! runner, which leaves a prompt-injected child nothing to forge: a foreign or
//! stale run id resolves to no row, never to another tenant's credential.
//!
//! # What this layer does not decide
//!
//! Any of it. The restriction check, the run-mode narrowing, the exchange and
//! the mapping from an outcome to a registry code all live in `afd_fleet`, where
//! they can be proven without an HTTP server. This function supplies the identity,
//! reads a body, and renders what comes back — which is the same division every
//! verb on this plane keeps.

use std::sync::Arc;

use af_core::error_code;
use af_wire::credentials::{MintCredentialRequest, MintCredentialResponse};
use afd_http::handler::Refusal;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::{IntoResponse as _, Response};

use crate::auth::RunnerIdentity;
use crate::handler::malformed;
use crate::services::{RunPlane as _, RunnerPlane};

/// The scoped event a failed mint is logged under.
const EVENT: &str = "runner_credential_mint_failed";

/// The refusal a body this daemon cannot read earns.
const DETAIL_MALFORMED: &str = "Malformed mint request body";

/// The `current_state` a mint names when the GitHub App was uninstalled or
/// revoked: no token can be minted until the workspace reconnects GitHub.
const STATE_RECONNECT_REQUIRED: &str = "reconnect_required";

/// The `current_state` a mint names when a newer run holds the fleet thread fence.
const STATE_SUPERSEDED: &str = "superseded";

/// Mints one short-lived credential for the child behind this runner.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUNNER_CREDENTIALS_MINT,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_mint_credential",
    summary = "Create a tool credential",
    description = concat!(
        "Creates a tool credential limited to the runner's current work assignment and heartbeat ",
        "fence. A superseded fence returns 409 `UZ-RUN-005` with `superseded`. A removed or ",
        "revoked GitHub App returns 409 `UZ-GH-001` with `reconnect_required`.",
    ),
    request_body = MintCredentialRequest<'_>,
    responses(
        (status = 200, description = afd_http::openapi::OK, body = MintCredentialResponse<'_>),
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
    body: Bytes,
) -> Response {
    // Borrowed out of `body`: the run id and the integration name both go
    // straight into a statement's parameters, so neither needs owning.
    let Ok(request) = afd_http::handler::read_strict_body::<MintCredentialRequest<'_>>(&body)
    else {
        return malformed(DETAIL_MALFORMED);
    };
    // Parsed here, so the run lookup's `::uuid` cast never decides the
    // answer: a value that cannot name any run is the caller's mistake.
    if let Err(refusal) = super::schedule::run(&request.run_id) {
        return refusal.into_response();
    }

    match services
        .runs()
        .mint(runner.id(), &request, services.now())
        .await
    {
        // The ONE place the token is written, and it is written into a response
        // body — never a log line, never a frame (RULE VLT). `Minted` zeroes it
        // when this borrow ends.
        Ok(minted) => (
            [(http::header::CACHE_CONTROL, "no-store")],
            Json(MintCredentialResponse {
                token: minted.token.as_str().into(),
                expires_at: minted.expires_at,
            }),
        )
            .into_response(),
        // Every refusal carries its own registry code and sentence. The one
        // conflict also names the state that refuses it, as a 409 must.
        Err(error) => Refusal::conflict_or_at(EVENT, conflict_state)(error).into_response(),
    }
}

/// The state a refused mint is in, when the refusal is a conflict.
fn conflict_state(error: &afd_fleet::Error) -> Option<&'static str> {
    if error.code() == error_code::GH_RECONNECT_REQUIRED {
        Some(STATE_RECONNECT_REQUIRED)
    } else if error.code() == error_code::RUN_STALE_FENCING_TOKEN {
        Some(STATE_SUPERSEDED)
    } else {
        None
    }
}

#[cfg(all(test, feature = "test-util"))]
mod tests {
    use super::{STATE_RECONNECT_REQUIRED, STATE_SUPERSEDED, conflict_state};

    /// Both conflict refusals name their state; non-conflict refusals name none.
    #[test]
    fn conflict_refusals_name_their_conflict_state() {
        assert_eq!(
            conflict_state(&afd_fleet::Error::github_reconnect_required()),
            Some(STATE_RECONNECT_REQUIRED)
        );
        assert_eq!(
            conflict_state(&afd_fleet::Error::stale_fence()),
            Some(STATE_SUPERSEDED)
        );
        assert_eq!(conflict_state(&afd_fleet::Error::mint_unconfigured()), None);
        assert_eq!(conflict_state(&afd_fleet::Error::run_not_found()), None);
    }
}
