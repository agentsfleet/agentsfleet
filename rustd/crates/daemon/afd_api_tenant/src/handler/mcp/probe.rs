//! `POST /v1/tenants/me/mcp-servers/{server_id}/probe`.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Instant;

use afd_api_wire::mcp::{McpProbeResponse, McpProbeToolView};
use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};

use super::{EVENT_PROBE, parse_server_id};
use crate::auth::{Acting, OrgContext};
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _};

/// `POST /v1/tenants/me/mcp-servers/{server_id}/probe`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/tenants/me/mcp-servers/{server_id}/probe",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "probe_mcp_server",
    summary = "Test connection and list tools on an organization MCP server",
    description = concat!(
        "Connects to the configured remote HTTPS MCP server, runs `initialize` ",
        "and `tools/list`, caches the discovered tool count, and returns the ",
        "advertised tools. Requires `connector:write` and, for a credential-backed server, `secret:write`.",
    ),
    params(
        afd_http::openapi::path::McpServer,
        afd_http::openapi::query::OptionalWorkspace,
    ),
    responses(
        (status = 200, description = "Live probe succeeded", body = McpProbeResponse<'_>),
        (status = 400, description = "Invalid identifier or missing inline token (`UZ-MCP-004`)"),
        (status = 404, description = "MCP server not found (`UZ-MCP-001`)"),
        (status = 502, description = "Upstream MCP server failed or timed out (`UZ-MCP-005`)"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn probe<D: TenantPlane>(
    State(services): State<Arc<D>>,
    OrgContext(owned): OrgContext,
    Acting(principal): Acting,
    Path(server_id): Path<String>,
) -> Result<Response, Refusal> {
    let id = parse_server_id(&server_id)?;
    let started = Instant::now();
    let servers = services.connectors().mcp();
    let record = servers
        .get(&owned.tenant, &id)
        .await
        .map_err(Refusal::at(EVENT_PROBE))?;
    super::authorize_credential(&principal, record.auth_kind)?;
    let outcome = servers
        .probe_record(&record, services.now())
        .await
        .map_err(Refusal::at(EVENT_PROBE))?;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let tools = outcome
        .tools
        .iter()
        .map(|tool| McpProbeToolView {
            name: Cow::Borrowed(&tool.name),
            description: Cow::Borrowed(&tool.description),
        })
        .collect();
    Ok(Json(McpProbeResponse {
        ok: true,
        tool_count: outcome.tool_count,
        tools,
        latency_ms,
        error: None,
    })
    .into_response())
}
