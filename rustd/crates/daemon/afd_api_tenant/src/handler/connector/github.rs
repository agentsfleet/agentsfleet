//! Authorized GitHub App repository and branch discovery routes
//! (`GET /v1/tenants/me/connectors/github/repositories` and
//! `GET /v1/tenants/me/connectors/github/repositories/{owner}/{name}/branches`).

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use afd_api_wire::connector::{
    GithubBranchView, GithubBranchesResponse, GithubRepositoriesResponse, GithubRepositoryView,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse as _, Response};
use serde::Deserialize;

use crate::auth::OrgContext;
use crate::handler::Refusal;
use crate::services::{GithubDirectory as _, GithubDiscoveryError, TenantPlane};

const DETAIL_NOT_CONNECTED: &str =
    "GitHub is not connected for this organization. Connect GitHub in Apps & tools first.";
const DETAIL_RECONNECT_REQUIRED: &str =
    "Your GitHub connection needs to be reconnected in Apps & tools.";
const DETAIL_GITHUB_UNAVAILABLE: &str =
    "Could not load repositories from GitHub right now. Try again shortly.";
const DETAIL_INVALID_REPO_SEGMENT: &str = "Repository owner and name must be valid GitHub names.";

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RepositoriesQuery {
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BranchesQuery {
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GithubRepoPath {
    pub owner: String,
    pub name: String,
}

/// `GET /v1/tenants/me/connectors/github/repositories`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/tenants/me/connectors/github/repositories",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "list_github_repositories",
    summary = "List authorized GitHub repositories for the organization",
    description = concat!(
        "Lists repositories accessible to the organization's connected GitHub App installation. ",
        "Returns `connected: false` with an empty list when GitHub is not connected. ",
        "Supports optional `?q=` filtering, `?cursor=` pagination, and `?workspace_id=` ",
        "for multi-organization users.",
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = GithubRepositoriesResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 502, description = afd_http::openapi::BAD_GATEWAY),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn repositories<D: TenantPlane>(
    State(services): State<Arc<D>>,
    OrgContext(owned): OrgContext,
    Query(query): Query<RepositoriesQuery>,
) -> Result<Response, Refusal> {
    let filter = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let cursor = query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    match services
        .github()
        .list_repositories(&owned.tenant, cursor, filter)
        .await
    {
        Ok(page) => Ok(Json(GithubRepositoriesResponse {
            connected: page.connected,
            items: page
                .items
                .into_iter()
                .map(|repo| GithubRepositoryView {
                    full_name: Cow::Owned(repo.full_name),
                    default_branch: Cow::Owned(repo.default_branch),
                    private: repo.private,
                })
                .collect(),
            next_cursor: page.next_cursor.map(Cow::Owned),
        })
        .into_response()),
        Err(GithubDiscoveryError::NotConnected) => Ok(Json(GithubRepositoriesResponse {
            connected: false,
            items: Vec::new(),
            next_cursor: None,
        })
        .into_response()),
        Err(error) => Err(github_discovery_refusal(error)),
    }
}

/// `GET /v1/tenants/me/connectors/github/repositories/{owner}/{name}/branches`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/tenants/me/connectors/github/repositories/{owner}/{name}/branches",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "list_github_repository_branches",
    summary = "List branches for an authorized GitHub repository",
    description = concat!(
        "Lists branches for an authorized repository on the organization's connected GitHub App. ",
        "Supports optional `?cursor=` pagination and `?workspace_id=` for multi-organization users.",
    ),
    params(afd_http::openapi::path::GithubRepository),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = GithubBranchesResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 403, description = afd_http::openapi::FORBIDDEN),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 502, description = afd_http::openapi::BAD_GATEWAY),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn branches<D: TenantPlane>(
    State(services): State<Arc<D>>,
    OrgContext(owned): OrgContext,
    Path(GithubRepoPath { owner, name }): Path<GithubRepoPath>,
    Query(query): Query<BranchesQuery>,
) -> Result<Response, Refusal> {
    if !is_valid_segment(&owner) || !is_valid_segment(&name) {
        return Err(Refusal::malformed(DETAIL_INVALID_REPO_SEGMENT));
    }
    let cursor = query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let page = services
        .github()
        .list_branches(&owned.tenant, &owner, &name, cursor)
        .await
        .map_err(github_discovery_refusal)?;
    Ok(Json(GithubBranchesResponse {
        default_branch: page.default_branch.map(Cow::Owned),
        items: page
            .items
            .into_iter()
            .map(|branch| GithubBranchView {
                name: Cow::Owned(branch),
            })
            .collect(),
        next_cursor: page.next_cursor.map(Cow::Owned),
    })
    .into_response())
}

pub(crate) fn github_discovery_refusal(error: GithubDiscoveryError) -> Refusal {
    match error {
        GithubDiscoveryError::NotConnected => Refusal::coded(
            error_code::FLEET_PROVIDER_NOT_CONNECTED,
            DETAIL_NOT_CONNECTED,
        ),
        GithubDiscoveryError::ReconnectRequired => {
            Refusal::coded(error_code::GH_RECONNECT_REQUIRED, DETAIL_RECONNECT_REQUIRED)
        }
        GithubDiscoveryError::UnauthorizedRepository(repo) => Refusal::coded_sentence(
            error_code::AUTH_FORBIDDEN,
            format!("Repository `{repo}` is not authorized on your GitHub connection."),
        ),
        GithubDiscoveryError::Unavailable(reason) => {
            let (event, detail) = (&"github_discovery_unavailable", reason.as_str());
            tracing::warn!(event, reason = detail);
            Refusal::coded(
                error_code::CONNECTOR_VENDOR_DEADLINE,
                DETAIL_GITHUB_UNAVAILABLE,
            )
        }
    }
}

fn is_valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 100
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}
