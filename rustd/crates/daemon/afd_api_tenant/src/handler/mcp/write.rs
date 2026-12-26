//! `POST`, `PATCH`, and `DELETE` handlers for `/v1/tenants/me/mcp-servers*`.

#[cfg(feature = "openapi")]
use afd_api_wire::mcp::McpServerView;
use std::sync::Arc;

use af_core::error_code;
use af_crypto::secret::SecretString;
use af_validate::Sentences;
use afd_api_wire::mcp::{CreateMcpServerRequest, NullablePatch, PatchMcpServerRequest};
use afd_app::error::detail;
use afd_app::mcp::{
    AuthKind, McpEndpointUrl, McpServerPatch, McpSlug, NewMcpServer, validate_create_auth,
    validate_display_name,
};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;
use http::{HeaderMap, StatusCode};

use super::{EVENT_WRITE, parse_if_match, parse_server_id, respond_record};
use crate::auth::{Acting, OrgContext};
use crate::handler::Refusal;
use crate::handler::input::{body as parse_body, expected};
use crate::services::{TenantPlane, WorkspaceApps as _};

/// The sentence each field out of its bounds earns.
const BOUNDS: Sentences = Sentences::new(
    &[
        ("slug", detail::MCP_SLUG),
        ("display_name", detail::MCP_DISPLAY_NAME),
        ("endpoint_url", detail::MCP_URL_INVALID),
        ("auth_kind", detail::MCP_AUTH_KIND),
        ("token", detail::MCP_TOKEN_INVALID),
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

/// `POST /v1/tenants/me/mcp-servers`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/tenants/me/mcp-servers",
    tag = afd_http::openapi::tag::APPS,
    operation_id = "create_mcp_server",
    summary = "Register an organization remote MCP server",
    description = concat!(
        "Registers a remote HTTPS MCP server for fleets across the organization. ",
        "Requires `app:write` and, for credential-backed servers, `secret:write`. ",
        "Inline tokens are write-only, sealed to the organization and server, and never returned.",
    ),
    params(afd_http::openapi::query::OptionalWorkspace),
    request_body = CreateMcpServerRequest,
    responses(
        (
            status = 201,
            description = "Created organization MCP server",
            body = McpServerView<'_>,
            headers(("ETag" = String)),
        ),
        (status = 400, description = "Invalid slug, endpoint URL (`UZ-MCP-003`), or missing inline token (`UZ-MCP-004`)"),
        (status = 409, description = "Slug already exists in this organization (`UZ-MCP-002`)"),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn create<D: TenantPlane>(
    State(services): State<Arc<D>>,
    OrgContext(owned): OrgContext,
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
    let token = req.token.map(SecretString::new);
    let (_validated_token, auth_header) =
        validate_create_auth(auth_kind, token.as_ref(), req.auth_header.as_deref())
            .map_err(Refusal::at(EVENT_WRITE))?;

    let saved = services
        .apps()
        .mcp()
        .create(
            &owned.tenant,
            NewMcpServer {
                slug,
                display_name,
                endpoint_url,
                auth_kind,
                token,
                auth_header,
                enabled: req.enabled,
            },
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    let (tenant_id, slug, auth_kind) = (
        owned.tenant.as_str(),
        saved.slug.as_str(),
        saved.auth_kind.as_str(),
    );
    tracing::info!(event = "mcp_server_added", tenant_id, slug, auth_kind); // log-id-allowed: tenant id correlates new organization MCP server audit trail

    Ok(respond_record(&saved, StatusCode::CREATED))
}

/// `PATCH /v1/tenants/me/mcp-servers/{server_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    patch,
    path = "/v1/tenants/me/mcp-servers/{server_id}",
    tag = afd_http::openapi::tag::APPS,
    operation_id = "update_mcp_server",
    summary = "Update an organization remote MCP server",
    description = concat!(
        "Updates display name, endpoint URL, authentication config, inline token, or enabled state. ",
        "Requires `app:write`, the current `ETag` in `If-Match`, and `secret:write` for credential-backed settings. ",
        "Omitting or leaving `token` blank preserves the saved token only when the normalized HTTPS endpoint, ",
        "auth kind, and case-insensitive header name are unchanged; changing any of those requires a new token.",
    ),
    params(
        afd_http::openapi::path::McpServer,
        afd_http::openapi::query::OptionalWorkspace,
        ("If-Match" = String, Header, description = "Required current strong resource tag."),
    ),
    request_body = PatchMcpServerRequest,
    responses(
        (
            status = 200,
            description = "Updated organization MCP server",
            body = McpServerView<'_>,
            headers(("ETag" = String)),
        ),
        (status = 400, description = "Invalid field, endpoint URL (`UZ-MCP-003`), or token required on routing change (`UZ-MCP-004`)"),
        (status = 404, description = "MCP server not found (`UZ-MCP-001`)"),
        (status = 412, description = "Stale `If-Match` resource tag"),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 428, description = "Missing `If-Match` resource tag"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn update<D: TenantPlane>(
    State(services): State<Arc<D>>,
    OrgContext(owned): OrgContext,
    Acting(principal): Acting,
    Path(server_id): Path<String>,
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

    let token = req
        .token
        .map(|raw| raw.trim().to_owned())
        .filter(|trimmed| !trimmed.is_empty())
        .map(SecretString::new);
    let auth_header = match req.auth_header {
        NullablePatch::Absent => None,
        NullablePatch::Clear => Some(None),
        NullablePatch::Set(v) => Some(Some(v)),
    };

    let servers = services.apps().mcp();
    let allow_secret_write =
        afd_auth::require_scope(&principal, &[afd_auth::Scope::SecretWrite]).is_ok();
    let saved = servers
        .update_authorized(
            &owned.tenant,
            &id,
            McpServerPatch {
                display_name: req.display_name,
                endpoint_url,
                auth_kind,
                token,
                auth_header,
                enabled: req.enabled,
                expected_version: Some(expected_version),
            },
            allow_secret_write,
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    Ok(respond_record(&saved, StatusCode::OK))
}

/// `DELETE /v1/tenants/me/mcp-servers/{server_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/tenants/me/mcp-servers/{server_id}",
    tag = afd_http::openapi::tag::APPS,
    operation_id = "delete_mcp_server",
    summary = "Delete an organization remote MCP server",
    description = concat!(
        "Removes a remote HTTPS MCP server and its sealed inline token from this organization. ",
        "Repeating the delete returns 204. Requires `app:write` and, for a credential-backed server, `secret:write`.",
    ),
    params(
        afd_http::openapi::path::McpServer,
        afd_http::openapi::query::OptionalWorkspace,
    ),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn remove<D: TenantPlane>(
    State(services): State<Arc<D>>,
    OrgContext(owned): OrgContext,
    Acting(principal): Acting,
    Path(server_id): Path<String>,
) -> Result<Response, Refusal> {
    let id = parse_server_id(&server_id)?;
    let servers = services.apps().mcp();
    let allow_secret_write =
        afd_auth::require_scope(&principal, &[afd_auth::Scope::SecretWrite]).is_ok();
    let _removed = servers
        .delete_authorized(&owned.tenant, &id, allow_secret_write)
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
