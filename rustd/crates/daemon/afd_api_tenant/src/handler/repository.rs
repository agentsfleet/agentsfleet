//! Provider-agnostic per-fleet checkout repository configuration
//! (`GET/POST .../repositories`, `PATCH/DELETE .../repositories/{repository_id}`).

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_validate::Sentences;
use afd_api_wire::access::{
    CreateFleetRepositoryRequest, FleetRepositoriesResponse, FleetRepository, GitProvider,
    UpdateFleetRepositoryRequest,
};
use afd_approval::{
    AddRepositoryOutcome, RemoveRepositoryOutcome, RepositoryRow, UpdateRepositoryOutcome,
};
use afd_http::handler::read_strict_body;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Unvalidated;
use http::StatusCode;
use serde::Deserialize;

use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::handler::connector::github::github_discovery_refusal;
use crate::handler::fleet::detail::{FleetPath, parse_fleet_id};
use crate::services::{FleetRepositories as _, GithubDirectory as _, TenantPlane};

const EVENT_LIST: &str = "fleet_repositories_list_failed";
const EVENT_ADD: &str = "fleet_repository_add_failed";
const EVENT_UPDATE: &str = "fleet_repository_update_failed";
const EVENT_REMOVE: &str = "fleet_repository_remove_failed";

const DETAIL_FLEET_NOT_FOUND: &str = "Fleet not found";
const DETAIL_FLEET_ARCHIVED: &str = "Archived fleets cannot edit checkout repositories";
const DETAIL_REPOSITORY_NOT_FOUND: &str = "Repository not found";
const DETAIL_BASENAME_CONFLICT: &str =
    "Another repository with the same folder name is already attached to this fleet";
const DETAIL_REPOSITORY_LIMIT: &str = "A fleet can attach at most 50 repositories";
const DETAIL_REPOSITORY_ID_INVALID: &str = "repository_id must be a valid UUIDv7";
const DETAIL_MALFORMED_BODY: &str =
    "Request body must be valid JSON with provider (github or gitlab) and repository";
const DETAIL_MALFORMED_UPDATE_BODY: &str =
    "Request body must be valid JSON with an optional base_branch";
const DETAIL_INVALID_REPOSITORY: &str =
    "repository must be owner/name for github or group/project for gitlab";
const DETAIL_INVALID_BASE_BRANCH: &str = "base_branch must be a valid Git branch name";

const ADD_SENTENCES: Sentences = Sentences::new(
    &[
        ("repository", DETAIL_INVALID_REPOSITORY),
        ("base_branch", DETAIL_INVALID_BASE_BRANCH),
    ],
    DETAIL_INVALID_REPOSITORY,
);

const UPDATE_SENTENCES: Sentences = Sentences::new(
    &[("base_branch", DETAIL_INVALID_BASE_BRANCH)],
    DETAIL_INVALID_BASE_BRANCH,
);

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
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 502, description = "GitHub repository verification failed (`UZ-CONN-003`)"),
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
    let parsed: CreateFleetRepositoryRequest<'_> =
        read_strict_body(&body).map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_BODY))?;
    let request = Unvalidated::new(parsed)
        .validate()
        .map_err(|report| Refusal::malformed(ADD_SENTENCES.pick(&report)))?;
    let repo = request.repository.trim();
    let base_branch = request
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty());

    if request.provider == GitProvider::Github {
        services
            .github()
            .verify_repositories(&owned.tenant, &[repo.to_owned()])
            .await
            .map_err(github_discovery_refusal)?;
    }

    let outcome = services
        .repositories()
        .add_repository(
            &owned.workspace,
            &fleet,
            request.provider.as_str(),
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
        AddRepositoryOutcome::FleetArchived => Err(fleet_archived()),
        AddRepositoryOutcome::BasenameConflict => Err(basename_conflict()),
        AddRepositoryOutcome::LimitReached => Err(Refusal::malformed(DETAIL_REPOSITORY_LIMIT)),
    }
}

/// `PATCH /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    patch,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "update_fleet_repository",
    summary = "Update a checkout repository's base branch",
    description = concat!(
        "Updates `base_branch` on one configured checkout repository row in place ",
        "(`null` or empty clears it back to the repository's default branch). ",
        "Changes apply to future runs without disturbing in-progress checkouts.",
    ),
    request_body = UpdateFleetRepositoryRequest<'_>,
    params(afd_http::openapi::path::FleetRepository),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = FleetRepository<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 502, description = "GitHub repository verification failed (`UZ-CONN-003`)"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn update<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetRepositoryPath {
        fleet_id,
        repository_id,
    }): Path<FleetRepositoryPath>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let repo_id = Uuid7::parse(&repository_id)
        .map_err(|_invalid| Refusal::malformed(DETAIL_REPOSITORY_ID_INVALID))?;
    let parsed: UpdateFleetRepositoryRequest<'_> = read_strict_body(&body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_UPDATE_BODY))?;
    let request = Unvalidated::new(parsed)
        .validate()
        .map_err(|report| Refusal::malformed(UPDATE_SENTENCES.pick(&report)))?;
    let base_branch = request
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty());

    let outcome = services
        .repositories()
        .update_repository(&owned.workspace, &fleet, &repo_id, base_branch)
        .await
        .map_err(Refusal::at(EVENT_UPDATE))?;
    match outcome {
        UpdateRepositoryOutcome::Updated(row) => Ok(Json(shown_repository(&row)).into_response()),
        UpdateRepositoryOutcome::RepositoryAbsent => Err(repository_not_found()),
        UpdateRepositoryOutcome::FleetAbsent => Err(fleet_not_found()),
        UpdateRepositoryOutcome::FleetArchived => Err(fleet_archived()),
    }
}

/// `DELETE /v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/repositories/{repository_id}",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "remove_fleet_repository",
    summary = "Remove a checkout repository from a fleet",
    description = "Removes a configured checkout repository row from a fleet. Repeating the delete returns 204.",
    params(afd_http::openapi::path::FleetRepository),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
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
    let repo_id = Uuid7::parse(&repository_id)
        .map_err(|_invalid| Refusal::malformed(DETAIL_REPOSITORY_ID_INVALID))?;
    let outcome = services
        .repositories()
        .remove_repository(&owned.workspace, &fleet, &repo_id)
        .await
        .map_err(Refusal::at(EVENT_REMOVE))?;
    match outcome {
        // Idempotent DELETE: absent repository on an existing fleet returns 204.
        RemoveRepositoryOutcome::Removed | RemoveRepositoryOutcome::RepositoryAbsent => {
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        RemoveRepositoryOutcome::FleetAbsent => Err(fleet_not_found()),
        RemoveRepositoryOutcome::FleetArchived => Err(fleet_archived()),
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

fn fleet_not_found() -> Refusal {
    Refusal::coded(error_code::AGENTSFLEET_NOT_FOUND, DETAIL_FLEET_NOT_FOUND)
}

fn fleet_archived() -> Refusal {
    Refusal::conflict(
        error_code::AGENTSFLEET_ARCHIVED,
        DETAIL_FLEET_ARCHIVED,
        "archived",
    )
}

fn repository_not_found() -> Refusal {
    Refusal::coded(
        error_code::AGENTSFLEET_NOT_FOUND,
        DETAIL_REPOSITORY_NOT_FOUND,
    )
}

fn basename_conflict() -> Refusal {
    Refusal::conflict(
        error_code::FLEET_REPOSITORY_CONFLICT,
        DETAIL_BASENAME_CONFLICT,
        "basename_conflict",
    )
}
