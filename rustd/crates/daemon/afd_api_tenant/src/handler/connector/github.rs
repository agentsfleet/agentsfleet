//! Authorized GitHub App repository and branch discovery routes
//! (`GET /v1/tenants/me/connectors/github/repositories` and
//! `GET /v1/tenants/me/connectors/github/repositories/{owner}/{name}/branches`).

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use af_validate::{Sentences, nul_free};
use afd_api_wire::connector::{
    GithubBranchView, GithubBranchesResponse, GithubRepositoriesResponse, GithubRepositoryView,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse as _, Response};
use garde::{Unvalidated, Validate};
use serde::Deserialize;

use crate::auth::OrgContext;
use crate::handler::Refusal;
use crate::services::{GithubDirectory as _, GithubDiscoveryError, TenantPlane};

const DETAIL_NOT_CONNECTED: &str =
    "GitHub is not connected for this organization. Connect GitHub in Apps & tools first.";
const DETAIL_RECONNECT_REQUIRED: &str =
    "Your GitHub connection needs to be reconnected in Apps & tools.";
const DETAIL_UNAUTHORIZED_REPOSITORY: &str =
    "One or more selected repositories are not authorized on your GitHub connection.";
const DETAIL_GITHUB_UNAVAILABLE: &str =
    "Could not load repositories from GitHub right now. Try again shortly.";
const DETAIL_INVALID_REPO_SEGMENT: &str = "Repository owner and name must be valid GitHub names.";
const DETAIL_INVALID_QUERY: &str = "Query parameters must be valid non-empty bounded strings.";
const DETAIL_INVALID_CURSOR: &str = "Cursor must be a bounded string without control characters.";

/// GitHub repository owner/name segment length limit enforced by GitHub itself.
const MAX_GITHUB_SEGMENT_BYTES: usize = 100;
/// Maximum substring query length (`owner/name` is at most 201 bytes).
const MAX_QUERY_BYTES: usize = 256;
/// Maximum opaque pagination cursor length.
const MAX_CURSOR_BYTES: usize = 64;

const REPO_QUERY_SENTENCES: Sentences = Sentences::new(
    &[
        ("q", DETAIL_INVALID_QUERY),
        ("cursor", DETAIL_INVALID_CURSOR),
    ],
    DETAIL_INVALID_QUERY,
);
const BRANCH_QUERY_SENTENCES: Sentences =
    Sentences::new(&[("cursor", DETAIL_INVALID_CURSOR)], DETAIL_INVALID_CURSOR);
const REPO_PATH_SENTENCES: Sentences = Sentences::new(
    &[
        ("owner", DETAIL_INVALID_REPO_SEGMENT),
        ("name", DETAIL_INVALID_REPO_SEGMENT),
    ],
    DETAIL_INVALID_REPO_SEGMENT,
);

#[derive(Debug, Default, Deserialize, Validate)]
pub(crate) struct RepositoriesQuery {
    #[serde(default)]
    #[garde(inner(length(bytes, max = MAX_CURSOR_BYTES), custom(nul_free)))]
    pub cursor: Option<String>,
    #[serde(default)]
    #[garde(inner(length(bytes, max = MAX_QUERY_BYTES), custom(nul_free)))]
    pub q: Option<String>,
}

#[derive(Debug, Default, Deserialize, Validate)]
pub(crate) struct BranchesQuery {
    #[serde(default)]
    #[garde(inner(length(bytes, max = MAX_CURSOR_BYTES), custom(nul_free)))]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, Validate)]
pub(crate) struct GithubRepoPath {
    #[garde(
        length(bytes, min = 1, max = MAX_GITHUB_SEGMENT_BYTES),
        custom(valid_repo_segment)
    )]
    pub owner: String,
    #[garde(
        length(bytes, min = 1, max = MAX_GITHUB_SEGMENT_BYTES),
        custom(valid_repo_segment)
    )]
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
    params(afd_http::openapi::query::GithubRepositories),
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
    let valid = Unvalidated::new(query)
        .validate()
        .map_err(|report| Refusal::malformed(REPO_QUERY_SENTENCES.pick(&report)))?;
    let filter = valid
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let cursor = valid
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
    params(
        afd_http::openapi::path::GithubRepository,
        afd_http::openapi::query::GithubBranches,
    ),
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
    Path(path): Path<GithubRepoPath>,
    Query(query): Query<BranchesQuery>,
) -> Result<Response, Refusal> {
    let valid_path = Unvalidated::new(path)
        .validate()
        .map_err(|report| Refusal::malformed(REPO_PATH_SENTENCES.pick(&report)))?;
    let valid_query = Unvalidated::new(query)
        .validate()
        .map_err(|report| Refusal::malformed(BRANCH_QUERY_SENTENCES.pick(&report)))?;
    let cursor = valid_query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let page = services
        .github()
        .list_branches(&owned.tenant, &valid_path.owner, &valid_path.name, cursor)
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
        GithubDiscoveryError::NotConnected => Refusal::conflict(
            error_code::FLEET_PROVIDER_NOT_CONNECTED,
            DETAIL_NOT_CONNECTED,
            "not_connected",
        ),
        GithubDiscoveryError::ReconnectRequired => Refusal::conflict(
            error_code::GH_RECONNECT_REQUIRED,
            DETAIL_RECONNECT_REQUIRED,
            "reconnect_required",
        ),
        GithubDiscoveryError::UnauthorizedRepository(_repo) => {
            Refusal::coded(error_code::AUTH_FORBIDDEN, DETAIL_UNAUTHORIZED_REPOSITORY)
        }
        GithubDiscoveryError::Unavailable(reason) => {
            let (event, error_code, detail) = (
                &"github_discovery_unavailable",
                error_code::CONNECTOR_VENDOR_DEADLINE.as_str(),
                reason.as_str(),
            );
            tracing::warn!(event, error_code, reason = detail);
            Refusal::coded(
                error_code::CONNECTOR_VENDOR_DEADLINE,
                DETAIL_GITHUB_UNAVAILABLE,
            )
        }
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom validator signature requires &()"
)]
fn valid_repo_segment(segment: &str, (): &()) -> garde::Result {
    let valid = segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(garde::Error::new("invalid repository segment"))
    }
}
