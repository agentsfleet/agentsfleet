use std::time::Duration;

use super::super::{AuthKind, HttpMcpProbe, McpProbe, ProbeTarget};

#[tokio::test]
async fn probe_rejects_blocked_ip_dns_failure_and_slow_server()
-> Result<(), Box<dyn std::error::Error>> {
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
