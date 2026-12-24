//! Where an app learns who signs its person in (RFC 9728). Read from
//! configuration alone, and the same on every hostname.

use std::sync::Arc;

use afd_api_tenant::services::McpConfig;
use afd_auth::scope_grant::MCP_GRANT_SCOPES;
use axum::response::{IntoResponse as _, Response};
use axum::{Extension, Json};
use http::{HeaderValue, header};

/// What an app needs to know before it can ask for a token.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub(crate) struct ProtectedResource<'a> {
    /// The MCP server's address, which a token must be requested for.
    resource: &'a str,
    /// The identity providers that issue tokens for it.
    authorization_servers: [&'a str; 1],
    /// Every scope a token for this server can carry.
    scopes_supported: [&'static str; MCP_GRANT_SCOPES.len()],
    /// Where a token may be presented.
    bearer_methods_supported: [&'static str; 1],
    /// The name to show the person.
    resource_name: &'static str,
}

impl<'a> ProtectedResource<'a> {
    fn of(config: &'a McpConfig) -> Self {
        Self {
            resource: config.resource(),
            authorization_servers: [config.issuer()],
            scopes_supported: MCP_GRANT_SCOPES.map(afd_auth::Scope::wire),
            bearer_methods_supported: ["header"],
            resource_name: super::PRODUCT,
        }
    }
}

/// `GET /.well-known/oauth-protected-resource/mcp`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/.well-known/oauth-protected-resource/mcp",
    tag = afd_http::openapi::tag::MCP,
    operation_id = "get_mcp_protected_resource",
    summary = "Get MCP server sign-in details",
    description = concat!(
        "Returns the MCP server's address, who issues tokens for it and the scopes they carry, ",
        "as RFC 9728 defines. Returns 404 where no MCP server is configured.",
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = ProtectedResource<'_>),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn at_resource(Extension(config): Extension<Arc<McpConfig>>) -> Response {
    document(&config)
}

/// `GET /.well-known/oauth-protected-resource`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/.well-known/oauth-protected-resource",
    tag = afd_http::openapi::tag::MCP,
    operation_id = "get_protected_resource",
    summary = "Get MCP server sign-in details at the root address",
    description = concat!(
        "Returns the same document as `/.well-known/oauth-protected-resource/mcp`, ",
        "for apps that look at the root address first.",
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = ProtectedResource<'_>),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn at_root(Extension(config): Extension<Arc<McpConfig>>) -> Response {
    document(&config)
}

/// The document `config` describes, the same at both addresses.
fn document(config: &McpConfig) -> Response {
    (
        [(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=300"),
        )],
        Json(ProtectedResource::of(config)),
    )
        .into_response()
}
