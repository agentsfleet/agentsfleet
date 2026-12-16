//! Malformed vendor bodies and callback URL edge cases for webhook registration.
#![cfg(feature = "test-util")]

use afd_connector::Provider;
use afd_connector::webhook_reg::{
    events_url, refresh_jira, register_jira, register_zoho, resolve_zoho_org_id, unregister_jira,
    unregister_zoho,
};

const CALLBACK: &str = "https://app.example.com/events";

#[tokio::test]
async fn registrations_return_none_on_malformed_or_truncated_vendor_bodies()
-> Result<(), Box<dyn std::error::Error>> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    af_core::test_util::trace::install_subscriber();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0_u8; 4096];
                let read = stream.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(buf.get(..read).unwrap_or_default());
                let raw: &[u8] = if head.contains("/bad-json/") {
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 8\r\nConnection: close\r\n\r\nnot-json"
                } else {
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort"
                };
                drop(stream.write_all(raw).await);
                drop(stream.shutdown().await);
            });
        }
    });
    #[expect(
        clippy::disallowed_methods,
        reason = "fixture requests go only to the loopback fault server"
    )]
    let client = reqwest::Client::builder().no_proxy().build()?;
    let pinned = Some(origin.as_str());
    assert!(
        register_jira(&client, pinned, "bad-json", "token", CALLBACK)
            .await
            .is_none()
    );
    assert!(
        register_jira(&client, pinned, "truncated", "token", CALLBACK)
            .await
            .is_none()
    );
    server.abort();
    Ok(())
}

#[test]
fn events_url_formats_encodes_and_rejects_invalid_bases() {
    assert_eq!(
        events_url(
            "https://api-dev.agentsfleet.net/",
            Provider::Jira,
            Some("cloud-123")
        )
        .as_deref(),
        Some("https://api-dev.agentsfleet.net/v1/connectors/jira/events?account_id=cloud-123")
    );
    assert_eq!(
        events_url(
            "https://api-dev.agentsfleet.net:8443",
            Provider::Zoho,
            Some("org a&b")
        )
        .as_deref(),
        Some("https://api-dev.agentsfleet.net:8443/v1/connectors/zoho/events?account_id=org+a%26b")
    );
    assert_eq!(
        events_url("https://api-dev.agentsfleet.net", Provider::Zoho, Some("")).as_deref(),
        Some("https://api-dev.agentsfleet.net/v1/connectors/zoho/events")
    );
    assert_eq!(
        events_url("https://api-dev.agentsfleet.net", Provider::Zoho, None).as_deref(),
        Some("https://api-dev.agentsfleet.net/v1/connectors/zoho/events")
    );
    assert_eq!(events_url("not-a-url", Provider::Jira, Some("c")), None);
    assert_eq!(
        events_url("mailto:ops@example.com", Provider::Jira, None),
        None
    );
}

#[tokio::test]
async fn registrations_return_none_when_vendor_is_unreachable()
-> Result<(), Box<dyn std::error::Error>> {
    #[expect(
        clippy::disallowed_methods,
        reason = "fixture requests go only to an unbound loopback port"
    )]
    let client = reqwest::Client::builder().no_proxy().build()?;
    let api = "https://desk.zoho.example";
    assert!(
        register_jira(
            &client,
            Some("http://127.0.0.1:1"),
            "cloud",
            "token",
            CALLBACK
        )
        .await
        .is_none()
    );
    assert!(!refresh_jira(&client, Some("http://127.0.0.1:1"), "cloud", "token", "17").await);
    assert!(!refresh_jira(&client, Some("not a url"), "cloud", "token", "17").await);
    unregister_jira(&client, Some("not a url"), "cloud", "token", "17").await;
    unregister_zoho(&client, Some("not a url"), api, "42", "token", "17").await;
    assert!(
        resolve_zoho_org_id(&client, Some("http://127.0.0.1:1"), api, "token")
            .await
            .is_none()
    );
    assert!(
        register_zoho(
            &client,
            Some("http://127.0.0.1:1"),
            api,
            "42",
            "token",
            CALLBACK
        )
        .await
        .is_none()
    );
    assert_eq!(
        afd_connector::webhook_reg::webhook_secret_key(Provider::Jira),
        Some("jira-webhook-secret")
    );
    assert_eq!(
        afd_connector::webhook_reg::webhook_secret_key(Provider::Zoho),
        None
    );
    Ok(())
}
