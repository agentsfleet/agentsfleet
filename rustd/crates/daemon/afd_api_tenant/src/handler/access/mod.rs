//! Effective per-fleet access (`GET .../access`) and per-fleet access
//! restrictions (`POST .../access-restrictions`, `DELETE .../access-restrictions/{id}`).

mod list;

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_observability::{AccessChange, FleetStep, Telemetry};
use af_validate::Sentences;
use afd_api_wire::access::{
    AccessRestrictionResponse, CreateAccessRestrictionRequest, namespace, resource_type,
};
use afd_approval::{RestoreOutcome, RestrictOutcome, RestrictionRow};
use afd_http::handler::read_strict_body;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Unvalidated;
use http::StatusCode;
use serde::Deserialize;

use crate::auth::{PersonIdentity, WorkspaceContext};
use crate::handler::Refusal;
use crate::handler::fleet::detail::{FleetPath, parse_fleet_id};
use crate::services::{FleetAccess as _, TenantPlane, WorkspaceConnectors as _};

#[cfg(feature = "openapi")]
pub(crate) use self::list::__path_list;
pub(crate) use self::list::list;

const EVENT_RESTRICT: &str = "access_restriction_create_failed";
const EVENT_RESTORE: &str = "access_restriction_delete_failed";

const DETAIL_FLEET_NOT_FOUND: &str = "Fleet not found";
const DETAIL_FLEET_ARCHIVED: &str = "Archived fleet cannot be modified";
const DETAIL_RESTRICTION_ID_INVALID: &str = "access_restriction_id must be a valid UUIDv7";
const DETAIL_MALFORMED_BODY: &str =
    "Request body must be valid JSON with namespace (vault or mcp) and name";
const DETAIL_INVALID_NAME: &str = "name must be a non-empty resource name (up to 128 bytes)";

const RESTRICT_SENTENCES: Sentences =
    Sentences::new(&[("name", DETAIL_INVALID_NAME)], DETAIL_INVALID_NAME);

#[derive(Debug, Deserialize)]
pub(crate) struct AccessRestrictionPath {
    pub fleet_id: String,
    pub access_restriction_id: String,
}

/// `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions",
    tag = afd_http::openapi::tag::ACCESS,
    operation_id = "create_fleet_access_restriction",
    summary = "Restrict a workspace app, secret, or MCP server on a fleet",
    description = concat!(
        "Explicitly opts a fleet out of inheriting a workspace app, host-bound secret, ",
        "or enabled MCP server. Idempotent: returns 201 when newly restricted and 200 when ",
        "already restricted. Requires `access:write`.",
    ),
    request_body = CreateAccessRestrictionRequest<'_>,
    params(afd_http::openapi::path::Fleet),
    responses(
        (status = 201, description = afd_http::openapi::CREATED, body = AccessRestrictionResponse<'_>),
        (status = 200, description = afd_http::openapi::OK, body = AccessRestrictionResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn create_restriction<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    person: PersonIdentity,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let parsed: CreateAccessRestrictionRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_BODY))?;
    let request = Unvalidated::new(parsed)
        .validate()
        .map_err(|report| Refusal::malformed(RESTRICT_SENTENCES.pick(&report)))?;

    let outcome = services
        .access()
        .restrict(
            &owned.workspace,
            &fleet,
            request.namespace.as_str(),
            request.name.as_ref(),
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_RESTRICT))?;

    match outcome {
        RestrictOutcome::Created(row) => {
            services.analytics().report(&Telemetry::Fleet {
                actor: Some(person.subject().to_owned()),
                step: FleetStep::AccessChanged {
                    fleet_id: fleet,
                    kind: analytics_kind(
                        services.as_ref(),
                        &row.resource_namespace,
                        &row.resource_name,
                    )
                    .await,
                    change: AccessChange::Revoked,
                },
            });
            Ok((StatusCode::CREATED, Json(shown_restriction(&row))).into_response())
        }
        RestrictOutcome::AlreadyRestricted(row) => {
            Ok((StatusCode::OK, Json(shown_restriction(&row))).into_response())
        }
        RestrictOutcome::FleetArchived => Err(Refusal::conflict(
            error_code::AGENTSFLEET_ARCHIVED,
            DETAIL_FLEET_ARCHIVED,
            afd_state::FleetStatus::Archived.as_str(),
        )),
        RestrictOutcome::FleetAbsent => Err(fleet_not_found()),
    }
}

/// `DELETE /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions/{access_restriction_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/access-restrictions/{access_restriction_id}",
    tag = afd_http::openapi::tag::ACCESS,
    operation_id = "delete_fleet_access_restriction",
    summary = "Lift an access restriction on a fleet",
    description = concat!(
        "Removes a per-fleet access restriction so the fleet inherits workspace access again. ",
        "Repeating the delete returns 204. If an `access_restore` approval card is open for ",
        "this resource, atomically approves the card and resumes the waiting turn. ",
        "Requires `approval:resolve`.",
    ),
    params(afd_http::openapi::path::AccessRestriction),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn restore_restriction<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    person: PersonIdentity,
    Path(AccessRestrictionPath {
        fleet_id,
        access_restriction_id,
    }): Path<AccessRestrictionPath>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let restriction = Uuid7::parse(&access_restriction_id)
        .map_err(|_invalid| Refusal::malformed(DETAIL_RESTRICTION_ID_INVALID))?;

    let outcome = services
        .access()
        .restore(&owned.workspace, &fleet, &restriction, person.subject())
        .await
        .map_err(Refusal::at(EVENT_RESTORE))?;

    match outcome {
        RestoreOutcome::Restored {
            resource_namespace,
            resource_name,
        } => {
            services.analytics().report(&Telemetry::Fleet {
                actor: Some(person.subject().to_owned()),
                step: FleetStep::AccessChanged {
                    fleet_id: fleet,
                    kind: analytics_kind(services.as_ref(), &resource_namespace, &resource_name)
                        .await,
                    change: AccessChange::Approved,
                },
            });
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        // Idempotent DELETE: absent restriction on an existing active fleet returns 204.
        RestoreOutcome::RestrictionAbsent => Ok(StatusCode::NO_CONTENT.into_response()),
        RestoreOutcome::FleetArchived => Err(Refusal::conflict(
            error_code::AGENTSFLEET_ARCHIVED,
            DETAIL_FLEET_ARCHIVED,
            afd_state::FleetStatus::Archived.as_str(),
        )),
        RestoreOutcome::FleetAbsent => Err(fleet_not_found()),
    }
}

pub(crate) fn shown_restriction(row: &RestrictionRow) -> AccessRestrictionResponse<'_> {
    AccessRestrictionResponse {
        id: Cow::Borrowed(&row.id),
        namespace: Cow::Borrowed(&row.resource_namespace),
        name: Cow::Borrowed(&row.resource_name),
        created_at: row.created_at,
    }
}

pub(crate) fn stored_resource_type(stored: &str) -> Option<&'static str> {
    [
        resource_type::APP,
        resource_type::SECRET,
        resource_type::MCP,
    ]
    .into_iter()
    .find(|known| *known == stored)
}

pub(super) fn fleet_not_found() -> Refusal {
    Refusal::coded(error_code::AGENTSFLEET_NOT_FOUND, DETAIL_FLEET_NOT_FOUND)
}

/// What an access change is counted as. The change has already committed, so a
/// catalogue that will not answer costs the count its kind and nothing else.
async fn analytics_kind<D: TenantPlane>(
    services: &D,
    resource_namespace: &str,
    resource_name: &str,
) -> &'static str {
    if resource_namespace == namespace::MCP {
        return resource_type::MCP;
    }
    match services.connectors().mcp().resolve(resource_name).await {
        Ok(Some(_provider)) => resource_type::APP,
        _ => resource_type::SECRET,
    }
}
