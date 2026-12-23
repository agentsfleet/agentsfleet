//! `POST /mcp`. The library speaks the protocol; this gives it the tools, the
//! address it answers on, and each request without its token.

use std::sync::Arc;

use afd_api_tenant::services::McpConfig;
use afd_http::handler::setup_input::TEXT_BODY_BYTES_MAX;
use axum::Extension;
use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use http::header::AUTHORIZATION;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tower::ServiceExt as _;

use super::catalogue::Catalogue;
use super::tools::Tools;
use crate::router::{self, Serving};

/// The library's service. It keeps no session, so any replica answers any call.
#[derive(Clone)]
pub(crate) struct Server(StreamableHttpService<Tools, NeverSessionManager>);

impl Server {
    pub(super) fn new<D: Serving>(
        config: &McpConfig,
        services: &Arc<D>,
        max_request_body: usize,
    ) -> Self {
        let catalogue = Catalogue::embedded();
        let router = router::tools(services, catalogue.routes(), max_request_body);
        let tools = Tools::new(catalogue, router, services.dashboard().as_str());
        let transport = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_allowed_hosts([config.host()])
            // With no origin listed, this refuses every browser page.
            .enforce_origin_validation()
            // The library's default is smaller than a message the API takes.
            .with_max_request_body_bytes(TEXT_BODY_BYTES_MAX);
        Self(StreamableHttpService::new(
            move || Ok(tools.clone()),
            Arc::new(NeverSessionManager::default()),
            transport,
        ))
    }
}

/// `POST /mcp`.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/mcp",
    tag = afd_http::openapi::tag::MCP,
    operation_id = "call_mcp_server",
    summary = "Call the MCP server",
    description = concat!(
        "Takes one JSON-RPC message of the Model Context Protocol and returns its answer. ",
        "A notification has none, and gets an empty 202. ",
        "Requires an access token issued for this server; a 401 names where to sign in, in its ",
        "`WWW-Authenticate` header. Returns 404 where no MCP server is configured.",
    ),
    request_body(content = serde_json::Value, content_type = "application/json"),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = serde_json::Value),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn call(
    Extension(Server(service)): Extension<Server>,
    request: Request,
) -> Response {
    let Ok(response) = service.oneshot(without_token(request)).await;
    response.map(Body::new)
}

/// The library hands every header to the code that runs a tool, and nothing
/// past the guard needs the token.
fn without_token(mut request: Request) -> Request {
    request.headers_mut().remove(AUTHORIZATION);
    request
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_stops_at_the_guard() {
        let mut request = Request::new(Body::empty());
        request.extensions_mut().insert("the proven person");
        request.headers_mut().insert(
            AUTHORIZATION,
            http::HeaderValue::from_static("Bearer fixture"),
        );

        let handed = without_token(request);

        assert_eq!(
            handed.extensions().get::<&str>(),
            Some(&"the proven person")
        );
        assert!(handed.headers().is_empty());
    }
}
