//! `GET /v1/workspaces/{workspace_id}/mcp-servers` and `GET .../mcp-servers/{server_id}`.

use std::sync::Arc;

use afd_api_wire::mcp::{McpServerView, McpServersResponse};
use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::{EVENT_READ, parse_server_id, respond_record, view_of};
use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _};

/// `GET /v1/workspaces/{workspace_id}/mcp-servers`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/mcp-servers",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "list_workspace_mcp_servers",
    summary = "List workspace remote MCP servers",
    description = concat!(
        "Lists every remote HTTPS MCP server configured in this workspace. ",
        "Requires the `connector:read` scope. Never returns vault secret bytes.",
    ),
    params(afd_http::openapi::path::Workspace),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = McpServersResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
) -> Result<Response, Refusal> {
    let records = services
        .connectors()
        .mcp()
        .list(&owned.workspace)
        .await
        .map_err(Refusal::at(EVENT_READ))?;
    let items: Vec<McpServerView<'_>> = records.iter().map(view_of).collect();
    Ok(Json(McpServersResponse { items }).into_response())
}

/// `GET /v1/workspaces/{workspace_id}/mcp-servers/{server_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/mcp-servers/{server_id}",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "get_workspace_mcp_server",
    summary = "Read one workspace remote MCP server",
    description = concat!(
        "Returns one configured remote HTTPS MCP server with its current strong `ETag`. ",
        "Requires the `connector:read` scope.",
    ),
    params(afd_http::openapi::path::WorkspaceMcpServer),
    responses(
        (
            status = 200,
            description = afd_http::openapi::OK,
            body = McpServerView<'_>,
            headers(("ETag" = String)),
        ),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn one<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path((_workspace, server_id)): Path<(String, String)>,
) -> Result<Response, Refusal> {
    let id = parse_server_id(&server_id)?;
    let record = services
        .connectors()
        .mcp()
        .get(&owned.workspace, &id)
        .await
        .map_err(Refusal::at(EVENT_READ))?;
    Ok(respond_record(&record, StatusCode::OK))
}
