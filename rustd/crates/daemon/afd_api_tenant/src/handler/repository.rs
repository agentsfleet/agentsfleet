//! Provider-agnostic per-fleet checkout repository configuration
//! (`GET/POST .../repositories`, `DELETE .../repositories/{repository_id}`).

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use afd_api_wire::access::{
    CreateFleetRepositoryRequest, FleetRepositoriesResponse, FleetRepository, provider,
};
use afd_approval::{AddRepositoryOutcome, RemoveRepositoryOutcome, RepositoryRow};
use afd_http::handler::read_strict_body;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;
use http::StatusCode;
use serde::Deserialize;

use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::handler::fleet::detail::{FleetPath, parse_fleet_id};
use crate::services::{FleetRepositories as _, TenantPlane};

const EVENT_LIST: &str = "fleet_repositories_list_failed";
const EVENT_ADD: &str = "fleet_repository_add_failed";
const EVENT_REMOVE: &str = "fleet_repository_remove_failed";

const DETAIL_FLEET_NOT_FOUND: &str = "Fleet not found";
const DETAIL_REPOSITORY_NOT_FOUND: &str = "Fleet repository not found";
const DETAIL_MALFORMED_BODY: &str = "Request body is not valid JSON";
const DETAIL_INVALID_REPOSITORY: &str =
    "provider must be github or gitlab and repository must be owner/name";

#[derive(Debug, Deserialize)]
pub(crate) struct FleetRepositoryPath {
    pub fleet_id: String,
    pub repository_id: String,
}

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "list_fleet_repositories",
    summary = "List checkout repositories configured on a fleet",
    description = "Returns the provider-agnostic checkout repositories cloned for this fleet.",
    params(afd_http::openapi::path::Fleet),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = FleetRepositoriesResponse<'_>),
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
    let rows = services
        .repositories()
        .list_repositories(&owned.workspace, &fleet)
        .await
        .map_err(Refusal::at(EVENT_LIST))?
        .ok_or_else(fleet_not_found)?;
    Ok(Json(FleetRepositoriesResponse {
        items: rows.iter().map(shown_repository).collect(),
    })
    .into_response())
}

/// `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "add_fleet_repository",
    summary = "Configure a checkout repository on a fleet",
    description = concat!(
        "Attaches a Git repository (such as GitHub `owner/name` or GitLab `group/project`) ",
        "for checkout at run start. Plain configuration with no approval card. ",
        "Re-posting an existing `(provider, repository)` updates its `base_branch`.",
    ),
    request_body = CreateFleetRepositoryRequest<'_>,
    params(afd_http::openapi::path::Fleet),
    responses(
        (status = 201, description = afd_http::openapi::CREATED, body = FleetRepository<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn add<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let request: CreateFleetRepositoryRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_BODY))?;
    request
        .validate()
        .map_err(|_invalid| Refusal::malformed(DETAIL_INVALID_REPOSITORY))?;
    let provider_name = request.provider.as_ref();
    if provider_name != provider::GITHUB && provider_name != provider::GITLAB {
        return Err(Refusal::malformed(DETAIL_INVALID_REPOSITORY));
    }
    let repo = request.repository.trim();
    if !valid_repository_path(repo) {
        return Err(Refusal::malformed(DETAIL_INVALID_REPOSITORY));
    }
    let base_branch = request
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty());

    let outcome = services
        .repositories()
        .add_repository(
            &owned.workspace,
            &fleet,
            provider_name,
            repo,
            base_branch,
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_ADD))?;

    match outcome {
        AddRepositoryOutcome::Added(row) => {
            Ok((StatusCode::CREATED, Json(shown_repository(&row))).into_response())
        }
        AddRepositoryOutcome::FleetAbsent => Err(fleet_not_found()),
    }
}

/// `DELETE /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "remove_fleet_repository",
    summary = "Remove a checkout repository from a fleet",
    description = "Removes a configured checkout repository row from a fleet.",
    params(afd_http::openapi::path::FleetRepository),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn remove<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetRepositoryPath {
        fleet_id,
        repository_id,
    }): Path<FleetRepositoryPath>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let repo_id = parse_repository_id(&repository_id)?;
    let outcome = services
        .repositories()
        .remove_repository(&owned.workspace, &fleet, &repo_id)
        .await
        .map_err(Refusal::at(EVENT_REMOVE))?;
    match outcome {
        RemoveRepositoryOutcome::Removed => Ok(StatusCode::NO_CONTENT.into_response()),
        RemoveRepositoryOutcome::RepositoryAbsent => Err(repository_not_found()),
        RemoveRepositoryOutcome::FleetAbsent => Err(fleet_not_found()),
    }
}

pub(crate) fn shown_repository(row: &RepositoryRow) -> FleetRepository<'_> {
    FleetRepository {
        id: Cow::Borrowed(&row.id),
        provider: Cow::Borrowed(&row.provider),
        repository: Cow::Borrowed(&row.repository),
        base_branch: row.base_branch.as_deref().map(Cow::Borrowed),
        created_at: row.created_at,
    }
}

fn valid_repository_path(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let Some(first) = parts.next() else {
        return false;
    };
    let rest: Vec<&str> = parts.collect();
    !rest.is_empty()
        && std::iter::once(first).chain(rest).all(|seg| {
            !seg.is_empty() && seg != "." && seg != ".." && !seg.contains(char::is_whitespace)
        })
}

fn parse_repository_id(raw: &str) -> Result<Uuid7, Refusal> {
    Uuid7::parse(raw).map_err(|_invalid_id| repository_not_found())
}

fn fleet_not_found() -> Refusal {
    Refusal::coded(error_code::AGENTSFLEET_NOT_FOUND, DETAIL_FLEET_NOT_FOUND)
}

fn repository_not_found() -> Refusal {
    Refusal::coded(
        error_code::FLEET_REPOSITORY_NOT_FOUND,
        DETAIL_REPOSITORY_NOT_FOUND,
    )
}
