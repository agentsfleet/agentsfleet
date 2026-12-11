//! HTTP failures that determine whether a semantic-memory operation may be retried.

#![expect(
    clippy::expect_used,
    reason = "a broken HTTP fixture must fail the test"
)]

use std::time::Duration;

use afd_db::test_util::mint_id;
use afd_memory::backend::mem0::{Mem0Config, Mem0HttpBackend};
use afd_memory::backend::{MemoryBackend, MemoryScope};
use axum::{Router, extract::Path, http::StatusCode, routing::post};
use tokio::net::TcpListener;

#[tokio::test]
async fn search_distinguishes_retryable_failures_without_exposing_response_bodies() {
    let router = Router::new()
        .route(
            "/{status}/memories/search",
            post(async |Path(status): Path<u16>| {
                (
                    StatusCode::from_u16(status).expect("HTTP status"),
                    "private-mem0-response",
                )
            }),
        )
        .route(
            "/slow/memories/search",
            post(async || std::future::pending::<String>().await),
        );
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener");
    let origin = listener.local_addr().expect("address");
    let server = tokio::spawn(async move { axum::serve(listener, router).await });
    let scope = MemoryScope {
        workspace_id: mint_id(),
        fleet_id: mint_id(),
        include_shared: false,
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "client only talks to the loopback test server"
    )]
    let client = reqwest::Client::new();
    for (endpoint, expected_code, retryable) in [
        ("401", "unauthorized", false),
        ("403", "unauthorized", false),
        ("429", "unavailable", true),
        ("503", "unavailable", true),
        ("400", "bad_response", false),
        ("200", "bad_response", false),
        ("slow", "timeout", true),
    ] {
        let backend = Mem0HttpBackend::new(
            client.clone(),
            Mem0Config::new(format!("http://{origin}/{endpoint}"), None),
        );
        let timeout = if endpoint == "slow" {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(5)
        };
        let err = backend
            .search(&scope, "release notes", 1, timeout)
            .await
            .expect_err("unsuccessful search");
        assert_eq!(
            (err.code(), err.is_retryable()),
            (expected_code, retryable),
            "{endpoint}"
        );
        assert!(!err.to_string().contains("private-mem0-response"));
    }
    server.abort();
}
