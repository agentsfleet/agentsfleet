//! Effective per-fleet access (`GET .../access`) and per-fleet access
//! restrictions (`POST .../access-restrictions`, `DELETE .../access-restrictions/{id}`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_observability::{AccessChange, FleetStep, Telemetry};
use afd_api_wire::access::{
    AccessEntry, AccessResponse, AccessRestrictionResponse, CreateAccessRestrictionRequest,
    namespace, resource_type, status,
};
use afd_approval::{RestoreOutcome, RestrictOutcome, RestrictionRow};
use afd_connector::Provider;
use afd_credential::secrets::{Connectors as _, Registry};
use afd_http::handler::read_strict_body;
use afd_vault::Kind;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;
use http::StatusCode;
use serde::Deserialize;

use crate::auth::{PersonIdentity, WorkspaceContext};
use crate::handler::Refusal;
use crate::handler::fleet::detail::{FleetPath, parse_fleet_id};
use crate::services::{
    FleetAccess as _, TenantPlane, WorkspaceConnectors as _, WorkspaceSecrets as _,
};

const EVENT_LIST: &str = "access_list_failed";
const EVENT_RESTRICT: &str = "access_restriction_create_failed";
const EVENT_RESTORE: &str = "access_restriction_delete_failed";

const DETAIL_FLEET_NOT_FOUND: &str = "Fleet not found";
const DETAIL_RESTRICTION_NOT_FOUND: &str = "Access restriction not found or already lifted";
const DETAIL_MALFORMED_BODY: &str = "Request body is not valid JSON";
const DETAIL_INVALID_RESTRICTION: &str =
    "namespace must be vault or mcp and name must be a non-empty resource name";

#[derive(Debug, Deserialize)]
pub(crate) struct AccessRestrictionPath {
    pub fleet_id: String,
    pub access_restriction_id: String,
}

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/access`.
///
/// Merges workspace-connected apps, host-bound static secrets, and enabled MCP
/// servers with this fleet's active `fleet.access_restrictions` rows.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/access",
    tag = afd_http::openapi::tag::ACCESS,
    operation_id = "list_fleet_access",
    summary = "List effective workspace access for a fleet",
    description = concat!(
        "Returns all workspace connected apps, host-bound secrets, and enabled MCP servers ",
        "available to this fleet by default, along with any explicit per-fleet restrictions ",
        "and open access-restore approval cards. Requires `access:read`.",
    ),
    params(afd_http::openapi::path::Fleet),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = AccessResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let restrictions = services
        .access()
        .list_restrictions(&owned.workspace, &fleet)
        .await
        .map_err(Refusal::at(EVENT_LIST))?
        .ok_or_else(fleet_not_found)?;
    let vault_entries = services
        .secrets()
        .list(&owned.workspace)
        .await
        .map_err(Refusal::at(EVENT_LIST))?;
    let mcp_servers = services
        .connectors()
        .mcp()
        .list(&owned.workspace)
        .await
        .map_err(Refusal::at(EVENT_LIST))?;

    let by_key: HashMap<(&str, &str), &RestrictionRow> = restrictions
        .iter()
        .map(|row| {
            (
                (row.resource_namespace.as_str(), row.resource_name.as_str()),
                row,
            )
        })
        .collect();

    let mut items: Vec<AccessEntry<'static>> = Vec::new();
    for entry in &vault_entries {
        match entry.kind() {
            Some(Kind::Connection) => {
                // Skip hosted MCP token connections (surfaced via MCP servers below).
                let Some(provider) = Provider::parse(&entry.name) else {
                    continue;
                };
                if provider.mcp_resource().is_some() {
                    continue;
                }
                let host = Registry::SHIPPED
                    .resolve(&entry.name)
                    .and_then(|c| c.allowed_hosts().first().copied())
                    .map(|h| Cow::Owned(h.to_owned()));
                items.push(build_entry(
                    namespace::VAULT,
                    resource_type::APP,
                    &entry.name,
                    app_label(provider),
                    host,
                    by_key
                        .get(&(namespace::VAULT, entry.name.as_str()))
                        .copied(),
                ));
            }
            Some(Kind::CustomSecret) => {
                let Some(host) = entry.host() else {
                    continue;
                };
                items.push(build_entry(
                    namespace::VAULT,
                    resource_type::SECRET,
                    &entry.name,
                    &entry.name,
                    Some(Cow::Owned(host.to_owned())),
                    by_key
                        .get(&(namespace::VAULT, entry.name.as_str()))
                        .copied(),
                ));
            }
            _ => {}
        }
    }

    for server in &mcp_servers {
        if !server.enabled {
            continue;
        }
        let label = if server.display_name.is_empty() {
            server.slug.as_str()
        } else {
            server.display_name.as_str()
        };
        items.push(build_entry(
            namespace::MCP,
            resource_type::MCP,
            &server.slug,
            label,
            None,
            by_key.get(&(namespace::MCP, server.slug.as_str())).copied(),
        ));
    }

    items.sort_by(|a, b| {
        a.resource_type
            .cmp(&b.resource_type)
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(Json(AccessResponse { items }).into_response())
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
    let request: CreateAccessRestrictionRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_BODY))?;
    request
        .validate()
        .map_err(|_invalid| Refusal::malformed(DETAIL_INVALID_RESTRICTION))?;
    let resource_namespace = request.namespace.as_ref();
    if resource_namespace != namespace::VAULT && resource_namespace != namespace::MCP {
        return Err(Refusal::malformed(DETAIL_INVALID_RESTRICTION));
    }

    let outcome = services
        .access()
        .restrict(
            &owned.workspace,
            &fleet,
            resource_namespace,
            request.name.as_ref(),
            person.subject(),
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
                    kind: analytics_kind(&row.resource_namespace),
                    change: AccessChange::Revoked,
                },
            });
            Ok((StatusCode::CREATED, Json(shown_restriction(&row))).into_response())
        }
        RestrictOutcome::AlreadyRestricted(row) => {
            Ok((StatusCode::OK, Json(shown_restriction(&row))).into_response())
        }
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
        "If an `access_restore` approval card is open for this resource, atomically approves ",
        "the card and resumes the waiting turn. Requires `approval:resolve`.",
    ),
    params(afd_http::openapi::path::AccessRestriction),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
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
    let restriction = parse_restriction(&access_restriction_id)?;

    let outcome = services
        .access()
        .restore(&owned.workspace, &fleet, &restriction, person.subject())
        .await
        .map_err(Refusal::at(EVENT_RESTORE))?;

    match outcome {
        RestoreOutcome::Restored {
            resource_namespace, ..
        } => {
            services.analytics().report(&Telemetry::Fleet {
                actor: Some(person.subject().to_owned()),
                step: FleetStep::AccessChanged {
                    fleet_id: fleet,
                    kind: analytics_kind(&resource_namespace),
                    change: AccessChange::Approved,
                },
            });
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        RestoreOutcome::RestrictionAbsent => Err(restriction_not_found()),
        RestoreOutcome::FleetAbsent => Err(fleet_not_found()),
    }
}

fn build_entry(
    resource_namespace: &'static str,
    kind: &'static str,
    name: &str,
    label: &str,
    host: Option<Cow<'static, str>>,
    restriction: Option<&RestrictionRow>,
) -> AccessEntry<'static> {
    match restriction {
        Some(row) => AccessEntry {
            restriction_id: Some(Cow::Owned(row.id.clone())),
            namespace: Cow::Borrowed(resource_namespace),
            resource_type: Cow::Borrowed(kind),
            name: Cow::Owned(name.to_owned()),
            label: Cow::Owned(label.to_owned()),
            host,
            status: Cow::Borrowed(status::RESTRICTED),
            pending_gate_id: row.pending_gate_id.clone().map(Cow::Owned),
            restricted_at: Some(row.created_at),
        },
        None => AccessEntry {
            restriction_id: None,
            namespace: Cow::Borrowed(resource_namespace),
            resource_type: Cow::Borrowed(kind),
            name: Cow::Owned(name.to_owned()),
            label: Cow::Owned(label.to_owned()),
            host,
            status: Cow::Borrowed(status::ALLOWED),
            pending_gate_id: None,
            restricted_at: None,
        },
    }
}

const fn app_label(provider: Provider) -> &'static str {
    match provider {
        Provider::GitHub => "GitHub",
        Provider::Slack => "Slack",
        Provider::Jira => "Jira",
        Provider::Linear => "Linear",
        Provider::Zoho => "Zoho",
        Provider::Pushover => "Pushover",
        Provider::NotionMcp => "Notion",
        Provider::SentryMcp => "Sentry",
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

fn analytics_kind(resource_namespace: &str) -> &'static str {
    if resource_namespace == namespace::MCP {
        resource_type::MCP
    } else {
        resource_type::APP
    }
}

fn parse_restriction(raw: &str) -> Result<Uuid7, Refusal> {
    Uuid7::parse(raw).map_err(|_invalid_id| restriction_not_found())
}

fn fleet_not_found() -> Refusal {
    Refusal::coded(error_code::AGENTSFLEET_NOT_FOUND, DETAIL_FLEET_NOT_FOUND)
}

fn restriction_not_found() -> Refusal {
    Refusal::coded(
        error_code::ACCESS_RESTRICTION_NOT_FOUND,
        DETAIL_RESTRICTION_NOT_FOUND,
    )
}
