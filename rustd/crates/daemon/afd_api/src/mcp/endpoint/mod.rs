//! `POST /mcp`. The library speaks the protocol; this gives it the tools, the
//! address it answers on, and each request without its token.

use std::sync::Arc;

use af_core::error_code;
use afd_api_tenant::services::McpConfig;
use afd_http::handler::setup_input::TEXT_BODY_BYTES_MAX;
use afd_http::handler::{Refusal, reject};
use afd_http::request_id::RequestId;
use axum::Extension;
use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use http::header::{AUTHORIZATION, CONTENT_TYPE};
use http::{HeaderValue, StatusCode};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tower::ServiceExt as _;

use super::catalogue::Catalogue;
use super::message;
use super::tools::Tools;
use crate::router::{self, Serving};

const DETAIL_WRONG_ADDRESS: &str =
    "Call the MCP server at the address its discovery document names, and not from a web page";
const DETAIL_NOT_SPOKEN: &str = "Send one JSON-RPC message as application/json, accept both application/json and \
     text/event-stream, and name a protocol version this server knows";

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
        Self::over(config.host(), tools)
    }

    /// Serves `tools` to requests addressed to `host`.
    fn over(host: &str, tools: Tools) -> Self {
        let transport = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_allowed_hosts([host])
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
        "Call it at the `resource` address its discovery document names; every other hostname ",
        "answers 403. Accept both `application/json` and `text/event-stream`. ",
        "Requires an access token issued for this server; a 401 names where to sign in, in its ",
        "`WWW-Authenticate` header. A message the protocol itself refuses is answered as a ",
        "JSON-RPC error, with 400, or 404 for an unknown method. ",
        "Returns 404 where no MCP server is configured.",
    ),
    request_body(content = serde_json::Value, content_type = "application/json"),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = serde_json::Value),
        (status = 400, description = afd_http::openapi::BAD_REQUEST, content(
            (afd_http::openapi::problem::ProblemBody = "application/problem+json"),
            (serde_json::Value = "application/json"),
        )),
        (status = 404, description = afd_http::openapi::NOT_FOUND, content(
            (afd_http::openapi::problem::ProblemBody = "application/problem+json"),
            (serde_json::Value = "application/json"),
        )),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn call(
    Extension(Server(service)): Extension<Server>,
    request: Request,
) -> Result<Response, Refusal> {
    let (parts, body) = request.into_parts();
    let body = Body::from(message::read(body).await?);
    let request = without_token(Request::from_parts(parts, body));
    let Ok(response) = service.oneshot(request).await;
    Ok(coded(response.map(Body::new)))
}

/// The library hands every header to the code that runs a tool, and nothing
/// past the guard needs the token.
fn without_token(mut request: Request) -> Request {
    request.headers_mut().remove(AUTHORIZATION);
    request
}

/// Gives a refusal the library writes as plain text the code and shape every
/// other refusal has. A JSON-RPC answer is the protocol's own and passes.
fn coded(response: Response) -> Response {
    let status = response.status();
    let json = HeaderValue::from_static("application/json");
    if status.is_success() || response.headers().get(CONTENT_TYPE) == Some(&json) {
        return response;
    }
    if status.is_server_error() {
        let code = error_code::INTERNAL_OPERATION_FAILED;
        let error_code = code.as_str();
        let event = "mcp_library_failed";
        let request_id = RequestId::current();
        let request_id = request_id.as_str();
        tracing::error!(error_code, event, request_id);
        return reject(code, af_core::error::DETAIL_OPERATION_FAILED);
    }
    if status == StatusCode::FORBIDDEN {
        return reject(error_code::AUTH_FORBIDDEN, DETAIL_WRONG_ADDRESS);
    }
    reject(error_code::INVALID_REQUEST, DETAIL_NOT_SPOKEN)
}

#[cfg(test)]
mod tests;
