//! Delete a fleet in any status; native reads and edits live in `native`.

use crate::auth::{PersonIdentity, WorkspaceContext};
use crate::handler::Refusal;
use crate::services::{FleetMemories as _, TenantPlane};
use afd_http::handler::fleet_refusal;
pub(crate) use afd_http::handler::{FleetPath, parse_fleet_id};
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::{HeaderMap, StatusCode};
use std::sync::Arc;

/// `DELETE /v1/workspaces/{workspace_id}/fleets/{fleet_id}` — purge a fleet in any status.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "delete_fleet",
    summary = "Permanently delete a fleet",
    description = concat!(
        "Permanently deletes the fleet, events, runs, schedules, timers, approvals, ",
        "grants, keys, and memory, in any status. A running fleet's live work ends ",
        "first. This cannot be undone. Archive is a separate operation: set the ",
        "status to `archived` to keep the history instead.",
    ),
    params(
        afd_http::openapi::path::Fleet,
        ("If-Match" = String, Header, description = "Required current resource tag"),
    ),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 412, description = "Stale resource tag"),
        (status = 428, description = "Current resource tag required"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn purge<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    person: PersonIdentity,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    headers: HeaderMap,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let expected = crate::handler::input::expected(&headers)?.ok_or_else(|| {
        Refusal::coded(
            af_core::error_code::FLEET_PRECONDITION,
            "Send the current fleet If-Match tag",
        )
    })?;
    let access = afd_fleet_lifecycle::Access {
        workspace: &owned.workspace,
        subject: person.subject(),
        verified: owned
            .user
            .as_ref()
            .map(|user| afd_fleet_lifecycle::VerifiedMember {
                user,
                tenant: &owned.tenant,
            }),
    };
    let creations = services.creations();
    let held = creations
        .hold_delete(access, &fleet, expected)
        .await
        .map_err(fleet_refusal)?;
    creations.delete(held).await.map_err(fleet_refusal)?;
    services
        .memories()
        .purge_fleet(&owned.workspace, &fleet)
        .await;
    Ok(StatusCode::NO_CONTENT.into_response())
}
