//! Unit proofs for hybrid `OpenAI` status classification, action parsing, and vector formatting.

use std::time::Duration;

use af_crypto::secret::SecretString;
use http::StatusCode;

use super::openai::{
    EMBEDDING_DIM, MAX_ERROR_BODY_BYTES, ReconcileAction, classify_status_with_code, embed_batch,
    embed_one, extract_provider_code, format_vector, parse_actions,
};
use crate::backend::hybrid::{DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig};

#[test]
fn classify_status_maps_retryability_without_leaking_body() {
    for (status, code, retryable) in [
        (StatusCode::UNAUTHORIZED, "unauthorized", false),
        (StatusCode::FORBIDDEN, "unauthorized", false),
        (StatusCode::TOO_MANY_REQUESTS, "unavailable", true),
        (StatusCode::SERVICE_UNAVAILABLE, "unavailable", true),
        (StatusCode::BAD_REQUEST, "bad_response", false),
    ] {
        let err = classify_status_with_code(status, None);
        assert_eq!((err.code(), err.is_retryable()), (code, retryable));
        assert_eq!(err.http_status(), Some(status.as_u16()));
    }
}

#[test]
fn parse_actions_handles_fenced_json_and_bounds_indices() {
    let raw = "```json\n{\"actions\":[\
        {\"op\":\"ADD\",\"text\":\"Staging is in eu-west.\"},\
        {\"op\":\"UPDATE\",\"id\":0,\"text\":\"Staging moved to us-east.\"},\
        {\"op\":\"UPDATE\",\"id\":\"1\",\"text\":\"Prod uses PgBouncer.\"},\
        {\"op\":\"UPDATE\",\"id\":99,\"text\":\"Out of range\"},\
        {\"op\":\"UPDATE\",\"id\":-1,\"text\":\"Negative index ignored\"},\
        {\"op\":\"UPDATE\",\"id\":true,\"text\":\"Bool index ignored\"},\
        {\"op\":\"UPDATE\",\"id\":null,\"text\":\"Null index ignored\"},\
        {\"op\":\"DELETE\",\"id\":1},\
        {\"op\":\"NONE\"}\
    ]}\n```";
    let parsed = parse_actions(raw, 2);
    assert_eq!(
        parsed.ok(),
        Some(vec![
            ReconcileAction::Add {
                text: "Staging is in eu-west.".to_owned(),
            },
            ReconcileAction::Update {
                index: 0,
                text: "Staging moved to us-east.".to_owned(),
            },
            ReconcileAction::Update {
                index: 1,
                text: "Prod uses PgBouncer.".to_owned(),
            },
            ReconcileAction::Delete { index: 1 },
        ])
    );
    assert_eq!(parse_actions("   ", 0).ok(), Some(Vec::new()));
    assert_eq!(
        parse_actions("not-json", 0).err().map(|e| e.code()),
        Some("bad_response")
    );
}

#[test]
fn format_vector_rejects_wrong_dimension_and_non_finite_values() {
    let refused = |values: &[f32]| format_vector(values).err().map(|e| e.to_string());
    assert_eq!(
        refused(&[0.0_f32; 4]).as_deref(),
        Some("the embedding model answered 4 numbers for a text, and memory needs 1536")
    );
    let mut bad = vec![0.0_f32; EMBEDDING_DIM];
    if let Some(slot) = bad.first_mut() {
        *slot = f32::NAN;
    }
    assert_eq!(
        refused(&bad).as_deref(),
        Some("the embedding model answered a value that is no number")
    );
    let ok = vec![0.5_f32; EMBEDDING_DIM];
    let formatted = format_vector(&ok);
    assert!(
        formatted
            .as_ref()
            .is_ok_and(|s| s.starts_with("[0.5,") && s.ends_with(']'))
    );
}

#[tokio::test]
async fn embed_batch_short_circuits_empty_input() {
    #[expect(
        clippy::disallowed_methods,
        reason = "client is never used because empty input short-circuits before HTTP"
    )]
    let client = reqwest::Client::new();
    let cfg = HybridConfig {
        openai_base_url: "http://127.0.0.1:1/v1".to_owned(),
        llm_model: DEFAULT_LLM_MODEL.to_owned(),
        embed_model: DEFAULT_EMBED_MODEL.to_owned(),
    };
    let key = SecretString::new("unused".to_owned());
    let res = embed_batch(&client, &cfg, &key, &[], Duration::from_secs(1)).await;
    assert_eq!(res.ok(), Some(Vec::new()));
}

#[test]
fn default_llm_model_uses_active_nano_tier() {
    assert_eq!(DEFAULT_LLM_MODEL, "gpt-5.4-nano");
    assert_eq!(DEFAULT_EMBED_MODEL, "text-embedding-3-small");
}

#[test]
fn provider_code_extraction_only_admits_allowlisted_codes() {
    let model_404 = br#"{"error":{"message":"The model does not exist","type":"invalid_request_error","code":"model_not_found"}}"#;
    assert_eq!(extract_provider_code(model_404), Some("model_not_found"));

    let err = classify_status_with_code(StatusCode::NOT_FOUND, extract_provider_code(model_404));
    assert_eq!(err.code(), "bad_response");
    assert_eq!(err.http_status(), Some(404));
    assert_eq!(err.provider_code(), Some("model_not_found"));

    let arbitrary = br#"{"error":{"code":"secret_customer_string_xyz","type":"custom"}}"#;
    assert_eq!(extract_provider_code(arbitrary), None);
    let plain =
        classify_status_with_code(StatusCode::BAD_GATEWAY, extract_provider_code(arbitrary));
    assert_eq!(plain.code(), "unavailable");
    assert_eq!(plain.http_status(), Some(502));
    assert_eq!(plain.provider_code(), None);

    for code in [
        "invalid_api_key",
        "insufficient_quota",
        "rate_limit_exceeded",
        "context_length_exceeded",
        "server_error",
    ] {
        let by_type = format!(r#"{{"error":{{"type":"{code}"}}}}"#);
        assert_eq!(extract_provider_code(by_type.as_bytes()), Some(code));
    }
}

#[expect(
    clippy::expect_used,
    reason = "loopback test helper asserts listener setup and error outcome"
)]
async fn call_loopback_error(response: Vec<u8>, stall_body: bool) -> crate::backend::BackendError {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener binds");
    let addr = listener.local_addr().expect("listener address");
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let response = response.clone();
            tokio::spawn(async move {
                let mut req = [0_u8; 1024];
                drop(stream.read(&mut req).await);
                drop(stream.write_all(&response).await);
                if stall_body {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
        }
    });
    #[expect(
        clippy::disallowed_methods,
        reason = "loopback test fixture exercising OpenAI error body streaming"
    )]
    let client = reqwest::Client::new();
    let cfg = HybridConfig {
        openai_base_url: format!("http://{addr}/v1"),
        llm_model: DEFAULT_LLM_MODEL.to_owned(),
        embed_model: DEFAULT_EMBED_MODEL.to_owned(),
    };
    let key = SecretString::new("test-key".to_owned());
    let timeout = if stall_body {
        Duration::from_millis(40)
    } else {
        Duration::from_secs(1)
    };
    let err = embed_one(&client, &cfg, &key, "hello", timeout)
        .await
        .expect_err("non-2xx returns structured error");
    server.abort();
    err
}

#[tokio::test]
async fn post_json_streams_bounded_provider_error_codes_from_http_responses() {
    let body_404 = r#"{"error":{"code":"model_not_found"}}"#;
    let resp_404 = format!(
        "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\n\r\n{body_404}",
        body_404.len()
    );
    let err_404 = call_loopback_error(resp_404.into_bytes(), false).await;
    assert_eq!(err_404.http_status(), Some(404));
    assert_eq!(err_404.provider_code(), Some("model_not_found"));

    let body_401 = r#"{"error":{"code":"invalid_api_key"}}"#;
    let resp_401 = format!(
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\n\r\n{body_401}",
        body_401.len()
    );
    let err_401 = call_loopback_error(resp_401.into_bytes(), false).await;
    assert_eq!(err_401.code(), "unauthorized");
    assert_eq!(err_401.http_status(), Some(401));
    assert_eq!(err_401.provider_code(), Some("invalid_api_key"));

    let huge = format!("{}{}", "x".repeat(MAX_ERROR_BODY_BYTES + 1024), body_404);
    let resp_huge = format!(
        "HTTP/1.1 502 Bad Gateway\r\nContent-Length: {}\r\n\r\n{huge}",
        huge.len()
    );
    let err_huge = call_loopback_error(resp_huge.into_bytes(), false).await;
    assert_eq!(err_huge.http_status(), Some(502));
    assert_eq!(err_huge.provider_code(), None);

    let stalled = b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 100\r\n\r\n{\"err".to_vec();
    let err_stalled = call_loopback_error(stalled, true).await;
    assert_eq!(err_stalled.http_status(), Some(503));
    assert_eq!(err_stalled.provider_code(), None);
}

#[expect(
    clippy::expect_used,
    reason = "loopback test helper serves one 500 then 200"
)]
async fn spawn_retry_server() -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let server_hits = Arc::clone(&hits);
    let vec_str = format!(
        r#"{{"data":[{{"index":0,"embedding":[{}]}}]}}"#,
        vec!["0.5"; EMBEDDING_DIM].join(",")
    );
    let ok_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{vec_str}",
        vec_str.len()
    );
    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut req = [0_u8; 1024];
            drop(stream.read(&mut req).await);
            let payload = if server_hits.fetch_add(1, Ordering::SeqCst) == 0 {
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 42\r\n\r\n{\"error\":{\"type\":\"server_error\",\"code\":\"\"}}"
            } else {
                ok_resp.as_str()
            };
            drop(stream.write_all(payload.as_bytes()).await);
        }
    });
    (addr, hits, handle)
}

#[tokio::test]
#[expect(
    clippy::expect_used,
    reason = "loopback test asserts inline retry recovery"
)]
async fn post_json_retries_transient_500_once() {
    use std::sync::atomic::Ordering;

    let (addr, hits, server) = spawn_retry_server().await;
    #[expect(
        clippy::disallowed_methods,
        reason = "loopback test client exercising inline retry"
    )]
    let client = reqwest::Client::new();
    let cfg = HybridConfig {
        openai_base_url: format!("http://{addr}/v1"),
        llm_model: DEFAULT_LLM_MODEL.to_owned(),
        embed_model: DEFAULT_EMBED_MODEL.to_owned(),
    };
    let embedded = embed_one(
        &client,
        &cfg,
        &SecretString::new("test-key".to_owned()),
        "retry-ok",
        Duration::from_secs(2),
    )
    .await
    .expect("transient 500 recovers on inline retry");
    assert!(embedded.starts_with("[0.5,"));
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn post_json_distinguishes_body_eof_and_malformed_json() {
    use af_observability::metrics::label::memory::MemoryOpOutcome;
    use std::error::Error as _;

    let truncated = b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\n{\"data\":[".to_vec();
    let err_eof = call_loopback_error(truncated, false).await;
    assert_eq!(err_eof.code(), "unavailable");
    assert!(err_eof.is_retryable());
    assert_eq!(err_eof.metric_outcome(), MemoryOpOutcome::Unavailable);
    assert_eq!(
        (err_eof.http_status(), err_eof.provider_code()),
        (None, None)
    );
    assert!(err_eof.source().is_some());
    assert!(err_eof.to_string().contains("unavailable"));

    let bad_json = b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nnot-json".to_vec();
    let err_bad = call_loopback_error(bad_json, false).await;
    assert_eq!(err_bad.code(), "bad_response");
    assert!(!err_bad.is_retryable());
    assert_eq!(err_bad.metric_outcome(), MemoryOpOutcome::BadResponse);
    assert_eq!(
        (err_bad.http_status(), err_bad.provider_code()),
        (None, None)
    );
    assert!(err_bad.source().is_some());
    assert!(err_bad.to_string().contains("bad response"));

    let stalled_ok = b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\n{\"data\":[".to_vec();
    let err_timeout = call_loopback_error(stalled_ok, true).await;
    assert_eq!(err_timeout.code(), "timeout");
    assert!(err_timeout.source().is_none());
}
