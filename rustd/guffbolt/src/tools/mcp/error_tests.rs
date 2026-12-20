//! Error and fallback labels exposed by the MCP adapter.

#![expect(
    clippy::expect_used,
    reason = "the fixture must reach its intended kind of error"
)]

use std::sync::Arc;

use rmcp::ServiceExt as _;
use rmcp::service::{ClientInitializeError, ServiceError};
use rmcp::transport::streamable_http_client::{
    AuthRequiredError, HttpStatusError, InsufficientScopeError,
    StreamableHttpClientTransportConfig, StreamableHttpError,
};
use rmcp::transport::{DynamicTransportError, StreamableHttpClientTransport};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::McpError;
use crate::tools::code;
use crate::tools::outbound::{Refused, testing::FixedLookup};

fn assert_error_cause(
    error: &McpError,
    expected_message: &str,
    expected_class: &str,
    expected_cause: Option<&str>,
) {
    assert_eq!(error.to_string(), expected_message);
    assert_eq!(error.error_class(), expected_class);
    assert_eq!(error.http_status(), None);
    let cause = std::error::Error::source(error).map(ToString::to_string);
    assert_eq!(cause.as_deref(), expected_cause);
}

#[tokio::test]
async fn mcp_spawn_initialization_and_service_errors_retain_distinct_causes() {
    let refused = McpError::from(Refused::new(code::EGRESS_DENIED, "refused by policy"));
    let timeout = tokio::time::timeout(std::time::Duration::ZERO, std::future::pending::<()>())
        .await
        .expect_err("an unresponsive server times out");
    let bad_client = crate::tools::outbound::client(
        std::time::Duration::from_secs(1),
        Arc::new(FixedLookup::default()),
    )
    .build()
    .expect("transport builds")
    .get("relative")
    .build()
    .expect_err("an outbound request requires a URL");

    assert_error_cause(
        &refused,
        "[egress_denied] refused by policy",
        "egress_refused",
        None,
    );
    assert_error_cause(
        &McpError::from(timeout),
        "the server did not answer within 300s",
        "timeout",
        Some("deadline has elapsed"),
    );
    let bad_client = McpError::from(bad_client);
    assert_eq!(bad_client.to_string(), "the HTTP client would not build");
    assert_eq!(bad_client.error_class(), "http_client");
    assert_eq!(bad_client.http_status(), None);
    assert!(std::error::Error::source(&bad_client).is_some());
    assert_error_cause(
        &McpError::from(crate::tools::env::EnvError::new(
            crate::tools::env::EnvErrorKind::Unavailable,
            "fixture unavailable",
        )),
        "the server's process would not start",
        "spawn",
        Some("fixture unavailable"),
    );
    assert_error_cause(
        &McpError::from(ClientInitializeError::ExpectedInitResponse(None)),
        "the server would not initialize",
        "initialize",
        Some("expect initialized response, but received: None"),
    );
    assert_error_cause(
        &McpError::from(ServiceError::TransportClosed),
        "the server would not answer",
        "service_error",
        Some("Transport closed"),
    );
}

async fn loopback_reqwest_status(raw_response: &'static [u8]) -> reqwest::Error {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener binds");
    let addr = listener.local_addr().expect("listener address");
    let server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut req = [0_u8; 512];
            drop(stream.read(&mut req).await);
            stream
                .write_all(raw_response)
                .await
                .expect("loopback response writes");
        }
    });
    #[expect(
        clippy::disallowed_methods,
        reason = "loopback test fixture generating a reqwest HTTP status error"
    )]
    let err = reqwest::Client::new()
        .get(format!("http://{addr}/mcp"))
        .send()
        .await
        .expect("loopback response arrives")
        .error_for_status()
        .expect_err("non-2xx produces status error");
    server.await.expect("loopback task completes");
    err
}

async fn connect_streamable_http_status(raw_response: &'static [u8]) -> McpError {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener binds");
    let addr = listener.local_addr().expect("listener address");
    let server = tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut req = [0_u8; 1024];
            drop(stream.read(&mut req).await);
            drop(stream.write_all(raw_response).await);
        }
    });
    #[expect(
        clippy::disallowed_methods,
        reason = "loopback test fixture exercising real rmcp StreamableHttpClientTransport"
    )]
    let client = reqwest::Client::new();
    let config = StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/mcp"));
    let transport = StreamableHttpClientTransport::with_client(client, config);
    let err = ().serve(transport).await.expect_err("non-2xx fails init");
    server.abort();
    McpError::from(err)
}

#[tokio::test]
async fn mcp_error_http_status_walks_reqwest_and_rmcp_auth_source_chains() {
    let resp = b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n";
    let wrapped_client = McpError::Client(loopback_reqwest_status(resp).await);
    assert_eq!(wrapped_client.error_class(), "http_client");
    assert_eq!(wrapped_client.http_status(), Some(503));

    let wrapped_service = McpError::from(ServiceError::TransportSend(
        DynamicTransportError::from_parts(
            "http",
            std::any::TypeId::of::<()>(),
            Box::new(loopback_reqwest_status(resp).await),
        ),
    ));
    assert_eq!(wrapped_service.error_class(), "service_error");
    assert_eq!(wrapped_service.http_status(), Some(503));

    let auth_401 = McpError::from(ServiceError::TransportSend(
        DynamicTransportError::from_parts(
            "http",
            std::any::TypeId::of::<()>(),
            Box::new(AuthRequiredError::new("Bearer".to_owned())),
        ),
    ));
    let scope_403 = McpError::from(ServiceError::TransportSend(
        DynamicTransportError::from_parts(
            "http",
            std::any::TypeId::of::<()>(),
            Box::new(InsufficientScopeError::new("Bearer".to_owned(), None)),
        ),
    ));
    let session_404 = McpError::from(ServiceError::TransportSend(
        DynamicTransportError::from_parts(
            "http",
            std::any::TypeId::of::<()>(),
            Box::new(StreamableHttpError::<reqwest::Error>::SessionExpired),
        ),
    ));
    let direct_status = McpError::from(ServiceError::TransportSend(
        DynamicTransportError::from_parts(
            "http",
            std::any::TypeId::of::<()>(),
            Box::new(HttpStatusError::new(429, None)),
        ),
    ));
    assert_eq!(auth_401.http_status(), Some(401));
    assert_eq!(scope_403.http_status(), Some(403));
    assert_eq!(session_404.http_status(), Some(404));
    assert_eq!(direct_status.http_status(), Some(429));
}

#[tokio::test]
async fn mcp_error_http_status_handles_streamable_client_and_non_status_variants() {
    let resp = b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n";
    let wrapped_client = McpError::from(ServiceError::TransportSend(
        DynamicTransportError::from_parts(
            "http",
            std::any::TypeId::of::<()>(),
            Box::new(StreamableHttpError::Client(
                loopback_reqwest_status(resp).await,
            )),
        ),
    ));
    let non_status = McpError::from(ServiceError::TransportSend(
        DynamicTransportError::from_parts(
            "http",
            std::any::TypeId::of::<()>(),
            Box::new(StreamableHttpError::<reqwest::Error>::UnexpectedEndOfStream),
        ),
    ));
    assert_eq!(wrapped_client.http_status(), Some(503));
    assert_eq!(non_status.http_status(), None);
}

#[tokio::test]
async fn mcp_error_http_status_extracts_real_streamable_http_initialize_failures() {
    let cases: [(&'static [u8], u16); 5] = [
        (
            b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"mcp\"\r\nContent-Length: 0\r\n\r\n",
            401,
        ),
        (b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n", 401),
        (
            b"HTTP/1.1 403 Forbidden\r\nWWW-Authenticate: Bearer error=\"insufficient_scope\"\r\nContent-Length: 0\r\n\r\n",
            403,
        ),
        (
            b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n",
            429,
        ),
        (
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
            503,
        ),
    ];
    for (raw, expected) in cases {
        let err = connect_streamable_http_status(raw).await;
        assert_eq!(err.error_class(), "initialize");
        assert_eq!(err.http_status(), Some(expected), "failed for {expected}");
    }

    let fallback = McpError::from(ClientInitializeError::LegacyFallbackFailed {
        discover: Box::new(ClientInitializeError::ExpectedInitResponse(None)),
        fallback: Box::new(ClientInitializeError::transport::<
            StreamableHttpClientTransport<reqwest::Client>,
        >(
            StreamableHttpError::<reqwest::Error>::HttpStatus(HttpStatusError::new(502, None)),
            "fallback",
        )),
    });
    assert_eq!(fallback.http_status(), Some(502));
}

#[test]
fn a_content_extension_without_a_media_type_gets_a_readable_label() {
    let content = serde_json::json!({ "type": "preview" });

    assert_eq!(super::part(&content), "[preview content]");
}
