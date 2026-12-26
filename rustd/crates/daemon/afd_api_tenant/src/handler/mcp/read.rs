//! `GET /v1/tenants/me/mcp-servers` and `GET /v1/tenants/me/mcp-servers/{server_id}`.

use std::sync::Arc;

use afd_api_wire::mcp::{McpServerView, McpServersResponse};
use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::{EVENT_READ, parse_server_id, respond_record, view_of};
use crate::auth::OrgContext;
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _};

/// `GET /v1/tenants/me/mcp-servers`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/tenants/me/mcp-servers",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "list_mcp_servers",
    summary = "List organization remote MCP servers",
    description = concat!(
        "Lists every remote HTTPS MCP server configured in this organization. ",
        "Requires the `connector:read` scope. Never returns saved token bytes.",
    ),
    params(afd_http::openapi::query::OptionalWorkspace),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = McpServersResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    OrgContext(owned): OrgContext,
) -> Result<Response, Refusal> {
    let records = services
        .connectors()
        .mcp()
        .list(&owned.tenant)
        .await
        .map_err(Refusal::at(EVENT_READ))?;
    let items: Vec<McpServerView<'_>> = records.iter().map(view_of).collect();
    Ok(Json(McpServersResponse { items }).into_response())
}

/// `GET /v1/tenants/me/mcp-servers/{server_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/tenants/me/mcp-servers/{server_id}",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "get_mcp_server",
    summary = "Read one organization remote MCP server",
    description = concat!(
        "Returns one configured remote HTTPS MCP server with its current strong `ETag`. ",
        "Requires the `connector:read` scope.",
    ),
    params(
        afd_http::openapi::path::McpServer,
        afd_http::openapi::query::OptionalWorkspace,
    ),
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
    OrgContext(owned): OrgContext,
    Path(server_id): Path<String>,
) -> Result<Response, Refusal> {
    let id = parse_server_id(&server_id)?;
    let record = services
        .connectors()
        .mcp()
        .get(&owned.tenant, &id)
        .await
        .map_err(Refusal::at(EVENT_READ))?;
    Ok(respond_record(&record, StatusCode::OK))
}
