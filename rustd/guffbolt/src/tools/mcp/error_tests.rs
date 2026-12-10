//! Error and fallback labels exposed by the MCP adapter.

#![expect(
    clippy::expect_used,
    reason = "the fixture must reach its intended kind of error"
)]

use std::sync::Arc;

use super::McpError;
use crate::tools::code;
use crate::tools::outbound::{Refused, testing::FixedLookup};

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
    let cases = [
        (
            McpError::from(crate::tools::env::EnvError::new(
                crate::tools::env::EnvErrorKind::Unavailable,
                "fixture unavailable",
            )),
            "the server's process would not start",
            "fixture unavailable",
        ),
        (
            McpError::from(rmcp::service::ClientInitializeError::ExpectedInitResponse(
                None,
            )),
            "the server would not initialize",
            "expect initialized response, but received: None",
        ),
        (
            McpError::from(rmcp::ServiceError::TransportClosed),
            "the server would not answer",
            "Transport closed",
        ),
    ];

    assert_eq!(refused.to_string(), "[egress_denied] refused by policy");
    assert!(std::error::Error::source(&refused).is_none());
    let late = McpError::from(timeout);
    assert_eq!(late.to_string(), "the server did not answer within 300s");
    assert!(std::error::Error::source(&late).is_some());
    let client = McpError::from(bad_client);
    assert_eq!(client.to_string(), "the HTTP client would not build");
    assert!(std::error::Error::source(&client).is_some());
    for (error, message, expected_cause) in cases {
        assert_eq!(error.to_string(), message);
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(cause.as_deref(), Some(expected_cause));
    }
}

#[test]
fn a_content_extension_without_a_media_type_gets_a_readable_label() {
    let content = serde_json::json!({ "type": "preview" });

    assert_eq!(super::part(&content), "[preview content]");
}
