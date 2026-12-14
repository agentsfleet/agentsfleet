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
        {\"op\":\"UPDATE\",\"id\":99,\"text\":\"Out of range\"},\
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
    assert_eq!(
        format_vector(&[0.0_f32; 4]).err().map(|e| e.code()),
        Some("bad_response")
    );
    let mut bad = vec![0.0_f32; EMBEDDING_DIM];
    if let Some(slot) = bad.first_mut() {
        *slot = f32::NAN;
    }
    assert_eq!(
        format_vector(&bad).err().map(|e| e.code()),
        Some("bad_response")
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
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut req = [0_u8; 1024];
            drop(stream.read(&mut req).await);
            drop(stream.write_all(&response).await);
            if stall_body {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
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
