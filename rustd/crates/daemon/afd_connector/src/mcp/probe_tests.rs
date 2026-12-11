use super::{extract_tools, parse_rpc_body};

#[test]
fn parses_json_and_sse_mcp_tools_list() -> crate::Result<()> {
    let json_body = br#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"search_issues","description":"Search Sentry issues"}]}}"#;
    let parsed = parse_rpc_body("application/json", json_body)?;
    let tools = extract_tools(&parsed)?;
    assert_eq!(tools.len(), 1);
    assert_eq!(
        tools.first().map(|t| t.name.as_str()),
        Some("search_issues")
    );

    let sse_body = b"event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"list_pages\",\"description\":\"List Notion pages\"},{\"name\":\"read_page\"}]}}\n\n";
    let sse_parsed = parse_rpc_body("text/event-stream; charset=utf-8", sse_body)?;
    let sse_tools = extract_tools(&sse_parsed)?;
    assert_eq!(sse_tools.len(), 2);
    assert_eq!(sse_tools.get(1).map(|t| t.name.as_str()), Some("read_page"));
    Ok(())
}

#[cfg(feature = "test-util")]
async fn mock_mcp_handler(
    axum::extract::State(initialized): axum::extract::State<
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    >,
    headers: axum::http::HeaderMap,
    raw: String,
) -> impl axum::response::IntoResponse {
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use serde_json::{Value, json};

    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if auth != "Bearer test-live-tok" {
        return (StatusCode::UNAUTHORIZED, HeaderMap::new(), "{}".to_owned());
    }
    let body: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert("content-type", HeaderValue::from_static("application/json"));
    match method {
        "initialize" => {
            resp_headers.insert("mcp-session-id", HeaderValue::from_static("sess-42"));
            (
                StatusCode::OK,
                resp_headers,
                json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}})
                    .to_string(),
            )
        }
        "notifications/initialized" => {
            initialized.store(true, std::sync::atomic::Ordering::Relaxed);
            (StatusCode::ACCEPTED, resp_headers, String::new())
        }
        "tools/list" => {
            let sid = headers
                .get("mcp-session-id")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            if sid != "sess-42" || !initialized.load(std::sync::atomic::Ordering::Relaxed) {
                return (StatusCode::BAD_REQUEST, resp_headers, "{}".to_owned());
            }
            let result = if body.pointer("/params/cursor").and_then(Value::as_str) == Some("next") {
                json!({"tools":[{"name":"get_issue","description":"Fetch one issue"}]})
            } else {
                json!({"tools":[{"name":"search_issues","description":"Search issues"}],"nextCursor":"next"})
            };
            (
                StatusCode::OK,
                resp_headers,
                json!({"jsonrpc":"2.0","id":body.get("id"),"result":result}).to_string(),
            )
        }
        _ => (StatusCode::BAD_REQUEST, resp_headers, "{}".to_owned()),
    }
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::disallowed_methods,
    reason = "loopback test HTTP client needs neither proxy nor production wrapper"
)]
#[tokio::test]
async fn http_mcp_probe_runs_initialize_session_and_tools_list()
-> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;

    use af_core::error_code;
    use af_crypto::secret::SecretString;
    use axum::Router;
    use axum::routing::post;
    use tokio::net::TcpListener;

    use super::{HttpMcpProbe, McpProbe, ProbeTarget};
    use crate::mcp::AuthKind;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let app = Router::new()
        .route("/mcp", post(mock_mcp_handler))
        .with_state(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        )));
    let handle = tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .no_proxy()
        .build()?;
    let probe = HttpMcpProbe::for_loopback_test(client, Duration::from_secs(5));
    let url = format!("http://{addr}/mcp");
    let secret = SecretString::new("test-live-tok".to_owned());
    let tools = probe
        .probe(&ProbeTarget {
            endpoint_url: &url,
            auth_kind: AuthKind::BearerSecret,
            auth_header: None,
            secret_token: Some(&secret),
        })
        .await?;
    assert_eq!(tools.len(), 2);
    assert_eq!(
        tools.first().map(|t| t.name.as_str()),
        Some("search_issues")
    );

    let wrong = SecretString::new("bad-tok".to_owned());
    let err = probe
        .probe(&ProbeTarget {
            endpoint_url: &url,
            auth_kind: AuthKind::BearerSecret,
            auth_header: None,
            secret_token: Some(&wrong),
        })
        .await
        .err();
    assert_eq!(
        err.as_ref().map(crate::Error::code),
        Some(error_code::MCP_PROBE_FAILED)
    );

    handle.abort();
    Ok(())
}

#[test]
fn rejects_unusable_catalog_replies_and_skips_unnamed_tools() -> crate::Result<()> {
    use serde_json::json;
    for (kind, bytes) in [
        ("application/json", &b"not JSON"[..]),
        ("application/json", &[0xff][..]),
        (
            "text/event-stream",
            &b"event: ping\ndata: heartbeat\n\n"[..],
        ),
    ] {
        assert_eq!(
            parse_rpc_body(kind, bytes).err().map(|e| e.code()),
            Some(af_core::error_code::MCP_PROBE_FAILED)
        );
    }
    assert_eq!(
        extract_tools(&json!({"result": {}}))
            .err()
            .map(|e| e.code()),
        Some(af_core::error_code::MCP_PROBE_FAILED)
    );
    let valid = extract_tools(&json!({"result": {"tools": [
        {"name":""}, {"description":"unnamed"}, {"name":"read"}
    ]}}))?;
    assert_eq!(valid.len(), 1);
    assert_eq!(
        valid
            .first()
            .map(|t| (t.name.as_str(), t.description.as_str())),
        Some(("read", ""))
    );
    Ok(())
}

#[tokio::test]
async fn a_public_numeric_endpoint_can_prepare_a_pinned_client_without_contacting_the_server()
-> Result<(), Box<dyn std::error::Error>> {
    use super::{DEFAULT_PROBE_TIMEOUT, HttpMcpProbe};
    #[expect(
        clippy::disallowed_methods,
        reason = "the test only constructs the client, without sending a request"
    )]
    let client = reqwest::Client::builder().no_proxy().build()?;
    HttpMcpProbe::new(client, DEFAULT_PROBE_TIMEOUT)
        .client_for("https://1.1.1.1/mcp")
        .await?;
    Ok(())
}

#[test]
fn custom_header_secrets_stay_sensitive_and_no_auth_leaves_requests_anonymous()
-> Result<(), Box<dyn std::error::Error>> {
    use super::{AuthKind, ProbeTarget, apply_auth};
    use af_crypto::secret::SecretString;
    #[expect(
        clippy::disallowed_methods,
        reason = "headers are inspected before sending any request"
    )]
    let client = reqwest::Client::builder().no_proxy().build()?;
    let url = "https://docs.example.com/mcp";
    let secret = SecretString::new("fixture-only".to_owned());
    let mut target = ProbeTarget {
        endpoint_url: url,
        auth_kind: AuthKind::HeaderSecret,
        auth_header: Some("x-docs-key"),
        secret_token: Some(&secret),
    };
    let built = apply_auth(client.post(url), &target)?.build()?;
    let credential = built.headers().get("x-docs-key").ok_or("custom header")?;
    assert_eq!(credential.to_str()?, secret.expose());
    assert!(credential.is_sensitive());
    assert!(!format!("{target:?}").contains(secret.expose()));
    target.auth_header = None;
    assert_eq!(
        apply_auth(client.post(url), &target)
            .err()
            .as_ref()
            .map(crate::Error::code),
        Some(af_core::error_code::MCP_PROBE_FAILED)
    );
    target.secret_token = None;
    assert_eq!(
        apply_auth(client.post(url), &target)
            .err()
            .as_ref()
            .map(crate::Error::code),
        Some(af_core::error_code::MCP_SECRET_NOT_FOUND)
    );
    target.auth_kind = AuthKind::None;
    let anonymous = apply_auth(client.post(url), &target)?.build()?;
    assert!(!anonymous.headers().contains_key("authorization"));
    assert!(!anonymous.headers().contains_key("x-docs-key"));
    let bad = SecretString::new("bad\nvalue".to_owned());
    for (kind, hdr, tok) in [
        (AuthKind::BearerSecret, None, Some(&bad)),
        (AuthKind::HeaderSecret, Some("bad name"), Some(&secret)),
        (AuthKind::HeaderSecret, Some("x-ok"), Some(&bad)),
    ] {
        let invalid = ProbeTarget {
            endpoint_url: url,
            auth_kind: kind,
            auth_header: hdr,
            secret_token: tok,
        };
        assert_eq!(
            apply_auth(client.post(url), &invalid)
                .err()
                .as_ref()
                .map(crate::Error::code),
            Some(af_core::error_code::MCP_PROBE_FAILED)
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_incomplete_session_never_returns_a_partial_catalog()
-> Result<(), Box<dyn std::error::Error>> {
    use super::{AuthKind, DEFAULT_PROBE_TIMEOUT, HttpMcpProbe, McpProbe, ProbeTarget};
    use axum::{Json, Router, routing::post};
    use serde_json::{Value, json};

    let app = Router::new()
        .route(
            "/refused",
            post(async || {
                Json(json!({
                    "jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"Method unavailable"}
                }))
            }),
        )
        .route(
            "/no-version",
            post(async || {
                Json(json!({
                    "jsonrpc":"2.0","id":1,"result":{}
                }))
            }),
        )
        .route(
            "/pages",
            post(async |Json(call): Json<Value>| {
                let id = call.get("id").and_then(Value::as_u64);
                let result = match call.get("method").and_then(Value::as_str) {
                    Some("initialize") => json!({"protocolVersion":"2025-03-26"}),
                    Some("tools/list") if id == Some(4) => json!({"tools":[]}),
                    Some("tools/list") => json!({"tools":[{"name":"search"}],"nextCursor":"more"}),
                    _ => Value::Null,
                };
                Json(json!({"jsonrpc":"2.0","id":id,"result":result}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(axum::serve(listener, app).into_future());
    let probe = HttpMcpProbe::for_loopback_test(
        afd_identity::direct(DEFAULT_PROBE_TIMEOUT).build()?,
        DEFAULT_PROBE_TIMEOUT,
    );
    for (path, reason) in [
        ("refused", "unsuccessful RPC response"),
        ("no-version", "protocol negotiation failed"),
        ("pages", "tool pagination exceeded its limit"),
    ] {
        let url = format!("http://{addr}/{path}");
        let target = ProbeTarget {
            endpoint_url: &url,
            auth_kind: AuthKind::None,
            auth_header: None,
            secret_token: None,
        };
        let error = probe.probe(&target).await.err().ok_or(reason)?;
        assert_eq!(error.code(), af_core::error_code::MCP_PROBE_FAILED);
        assert!(error.to_string().contains(reason), "{error}");
    }
    server.abort();
    Ok(())
}

#[tokio::test]
async fn probe_rejects_blocked_ip_dns_failure_and_slow_server()
-> Result<(), Box<dyn std::error::Error>> {
    use super::{AuthKind, HttpMcpProbe, McpProbe, ProbeTarget};
    use std::time::Duration;

    #[expect(
        clippy::disallowed_methods,
        reason = "loopback probe client for timeout and SSRF rejection tests"
    )]
    let client = reqwest::Client::builder().no_proxy().build()?;
    let prod = HttpMcpProbe::new(client.clone(), Duration::from_millis(200));
    assert_eq!(
        prod.client_for("https://127.0.0.1/mcp")
            .await
            .err()
            .map(|e| e.code()),
        Some(af_core::error_code::MCP_URL_INVALID)
    );
    assert_eq!(
        prod.client_for("https://nonexistent.invalid/mcp")
            .await
            .err()
            .map(|e| e.code()),
        Some(af_core::error_code::MCP_PROBE_FAILED)
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let hang = tokio::spawn(async move {
        if let Ok((_sock, _)) = listener.accept().await {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    let fast = HttpMcpProbe::for_loopback_test(client, Duration::from_millis(25));
    let url = format!("http://{addr}/mcp");
    let err = fast
        .probe(&ProbeTarget {
            endpoint_url: &url,
            auth_kind: AuthKind::None,
            auth_header: None,
            secret_token: None,
        })
        .await
        .err()
        .ok_or("timeout")?;
    assert_eq!(err.code(), af_core::error_code::MCP_PROBE_FAILED);
    hang.abort();
    Ok(())
}
