//! `POST`, `PATCH`, and `DELETE` handlers for `/v1/workspaces/{workspace_id}/mcp-servers*`.

#[cfg(feature = "openapi")]
use afd_api_wire::mcp::McpServerView;
use std::sync::Arc;

use af_core::error_code;
use af_validate::Sentences;
use afd_api_wire::mcp::{CreateMcpServerRequest, NullablePatch, PatchMcpServerRequest};
use afd_connector::error::detail;
use afd_connector::mcp::{
    AuthKind, McpEndpointUrl, McpServerPatch, McpSlug, NewMcpServer, validate_auth_parts,
    validate_display_name,
};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;
use http::{HeaderMap, StatusCode};

use super::{EVENT_WRITE, parse_if_match, parse_server_id, respond_record};
use crate::auth::{Acting, WorkspaceContext};
use crate::handler::Refusal;
use crate::handler::input::{body as parse_body, expected};
use crate::services::{TenantPlane, WorkspaceConnectors as _};

/// The sentence each field out of its bounds earns.
const BOUNDS: Sentences = Sentences::new(
    &[
        ("slug", detail::MCP_SLUG),
        ("display_name", detail::MCP_DISPLAY_NAME),
        ("endpoint_url", detail::MCP_URL_INVALID),
        ("auth_kind", detail::MCP_AUTH_KIND),
        ("secret_name", detail::MCP_SECRET_NAME),
    ],
    detail::MCP_AUTH_HEADER,
);

/// A field out of its bounds, named; an address under its own code, so the
/// dashboard shows the person what an address must be.
fn out_of_bounds(report: &garde::Report) -> Refusal {
    match BOUNDS.pick(report) {
        address @ detail::MCP_URL_INVALID => Refusal::coded(error_code::MCP_URL_INVALID, address),
        field => Refusal::malformed(field),
    }
}

/// `POST /v1/workspaces/{workspace_id}/mcp-servers`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/mcp-servers",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "create_workspace_mcp_server",
    summary = "Register a workspace remote MCP server",
    description = concat!(
        "Registers a remote HTTPS MCP server for every fleet in this workspace. ",
        "Requires `connector:write` and, for a vault credential, `secret:write`. Supply vault references only; ",
        "authenticated servers reference an existing workspace vault secret.",
    ),
    params(afd_http::openapi::path::Workspace),
    request_body = CreateMcpServerRequest,
    responses(
        (
            status = 201,
            description = "Created workspace MCP server",
            body = McpServerView<'_>,
            headers(("ETag" = String)),
        ),
        (status = 400, description = "Invalid slug, endpoint URL (`UZ-MCP-003`), or missing vault secret (`UZ-MCP-004`)"),
        (status = 409, description = "Slug already exists in this workspace (`UZ-MCP-002`)"),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn create<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Acting(principal): Acting,
    raw_body: Bytes,
) -> Result<Response, Refusal> {
    let req: CreateMcpServerRequest = parse_body(&raw_body)?;
    req.validate().map_err(|report| out_of_bounds(&report))?;

    let slug = McpSlug::parse(&req.slug).map_err(Refusal::at(EVENT_WRITE))?;
    let display_name =
        validate_display_name(&req.display_name).map_err(Refusal::at(EVENT_WRITE))?;
    let endpoint_url =
        McpEndpointUrl::parse(&req.endpoint_url).map_err(Refusal::at(EVENT_WRITE))?;
    let auth_kind =
        AuthKind::parse(&req.auth_kind).ok_or_else(|| Refusal::malformed(detail::MCP_AUTH_KIND))?;
    super::authorize_credential(&principal, auth_kind)?;
    let (secret_name, auth_header) = validate_auth_parts(
        auth_kind,
        req.secret_name.as_deref(),
        req.auth_header.as_deref(),
    )
    .map_err(Refusal::at(EVENT_WRITE))?;

    let saved = services
        .connectors()
        .mcp()
        .create(
            &owned.workspace,
            NewMcpServer {
                slug,
                display_name,
                endpoint_url,
                auth_kind,
                secret_name,
                auth_header,
                enabled: req.enabled,
            },
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    let (workspace_id, slug, auth_kind) = (
        owned.workspace.as_str(),
        saved.slug.as_str(),
        saved.auth_kind.as_str(),
    );
    tracing::info!(event = "mcp_server_added", workspace_id, slug, auth_kind);

    Ok(respond_record(&saved, StatusCode::CREATED))
}

/// `PATCH /v1/workspaces/{workspace_id}/mcp-servers/{server_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    patch,
    path = "/v1/workspaces/{workspace_id}/mcp-servers/{server_id}",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "update_workspace_mcp_server",
    summary = "Update a workspace remote MCP server",
    description = concat!(
        "Updates display name, endpoint URL, authentication config, or enabled state. ",
        "Requires `connector:write`, the current `ETag` in `If-Match`, and `secret:write` for credential-backed settings.",
    ),
    params(
        afd_http::openapi::path::WorkspaceMcpServer,
        ("If-Match" = String, Header, description = "Required current strong resource tag."),
    ),
    request_body = PatchMcpServerRequest,
    responses(
        (
            status = 200,
            description = "Updated workspace MCP server",
            body = McpServerView<'_>,
            headers(("ETag" = String)),
        ),
        (status = 400, description = "Invalid field, endpoint URL (`UZ-MCP-003`), or missing vault secret (`UZ-MCP-004`)"),
        (status = 404, description = "MCP server not found (`UZ-MCP-001`)"),
        (status = 412, description = "Stale `If-Match` resource tag"),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 428, description = "Missing `If-Match` resource tag"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn update<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Acting(principal): Acting,
    Path((_workspace, server_id)): Path<(String, String)>,
    headers: HeaderMap,
    raw_body: Bytes,
) -> Result<Response, Refusal> {
    let id = parse_server_id(&server_id)?;
    let tag = expected(&headers)?.ok_or_else(|| {
        Refusal::coded(
            error_code::FLEET_PRECONDITION,
            "Send the current MCP server ETag in If-Match",
        )
    })?;
    let expected_version = parse_if_match(tag)?;

    let req: PatchMcpServerRequest = parse_body(&raw_body)?;
    req.validate().map_err(|report| out_of_bounds(&report))?;

    let endpoint_url = req
        .endpoint_url
        .as_deref()
        .map(McpEndpointUrl::parse)
        .transpose()
        .map_err(Refusal::at(EVENT_WRITE))?;
    let auth_kind = req
        .auth_kind
        .as_deref()
        .map(|raw| AuthKind::parse(raw).ok_or_else(|| Refusal::malformed(detail::MCP_AUTH_KIND)))
        .transpose()?;

    let secret_name = match req.secret_name {
        NullablePatch::Absent => None,
        NullablePatch::Clear => Some(None),
        NullablePatch::Set(v) => Some(Some(v)),
    };
    let auth_header = match req.auth_header {
        NullablePatch::Absent => None,
        NullablePatch::Clear => Some(None),
        NullablePatch::Set(v) => Some(Some(v)),
    };

    let servers = services.connectors().mcp();
    let current = servers
        .get(&owned.workspace, &id)
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;
    super::authorize_credential(&principal, current.auth_kind)?;
    if let Some(next_kind) = auth_kind {
        super::authorize_credential(&principal, next_kind)?;
    }
    let saved = servers
        .update(
            &owned.workspace,
            &id,
            McpServerPatch {
                display_name: req.display_name,
                endpoint_url,
                auth_kind,
                secret_name,
                auth_header,
                enabled: req.enabled,
                expected_version: Some(expected_version),
            },
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    Ok(respond_record(&saved, StatusCode::OK))
}

/// `DELETE /v1/workspaces/{workspace_id}/mcp-servers/{server_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/workspaces/{workspace_id}/mcp-servers/{server_id}",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "delete_workspace_mcp_server",
    summary = "Delete a workspace remote MCP server",
    description = concat!(
        "Removes a remote HTTPS MCP server from this workspace. Repeating the ",
        "delete returns 204. Requires the `connector:write` scope.",
    ),
    params(afd_http::openapi::path::WorkspaceMcpServer),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn remove<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path((_workspace, server_id)): Path<(String, String)>,
) -> Result<Response, Refusal> {
    let id = parse_server_id(&server_id)?;
    let _removed = services
        .connectors()
        .mcp()
        .delete(&owned.workspace, &id)
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
