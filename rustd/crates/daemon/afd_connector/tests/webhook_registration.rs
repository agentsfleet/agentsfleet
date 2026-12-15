//! The provider's registration ID is retained only after it accepts the subscription.
#![cfg(feature = "test-util")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_crypto::secret::SecretString;
use afd_connector::Provider;
use afd_connector::webhook_reg::{
    events_url, register_jira, register_zoho, resolve_linear_org_id, resolve_zoho_org_id,
    unregister_jira,
};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde_json::{Value, json};

#[tokio::test]
async fn registrations_use_vendor_specific_accounts_and_acknowledged_ids()
-> Result<(), Box<dyn std::error::Error>> {
    let removed = Arc::new(AtomicBool::new(false));
    let app = vendor_routes(Arc::clone(&removed));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let vendor = tokio::spawn(async move { axum::serve(listener, app).await });
    let pinned = Some(origin.as_str());
    #[expect(
        clippy::disallowed_methods,
        reason = "fixture requests go only to the loopback vendor"
    )]
    let client = reqwest::Client::builder().no_proxy().build()?;
    let signing = SecretString::new("signing".to_owned());
    let jira_id = register_jira(&client, pinned, "cloud", "token", CALLBACK, &signing)
        .await
        .ok_or("Jira registration")?;
    assert_eq!(jira_id, "17");
    unregister_jira(&client, pinned, "cloud", "token", &jira_id).await;
    assert!(removed.load(Ordering::SeqCst));
    let api = "https://desk.zoho.example";
    let org = resolve_zoho_org_id(&client, pinned, api, "token")
        .await
        .ok_or("Zoho organization")?;
    assert_eq!(org, "42");
    assert_eq!(
        register_zoho(&client, pinned, api, &org, "token", CALLBACK, &signing)
            .await
            .as_deref(),
        Some("zoho-hook")
    );
    assert_eq!(
        resolve_linear_org_id(&client, pinned, "token")
            .await
            .as_deref(),
        Some("linear-team")
    );
    assert!(
        register_jira(&client, pinned, "rejected", "token", CALLBACK, &signing)
            .await
            .is_none()
    );
    assert!(
        register_jira(&client, pinned, "unknown", "token", CALLBACK, &signing)
            .await
            .is_none()
    );
    assert_eq!(
        register_jira(&client, pinned, "direct", "token", CALLBACK, &signing)
            .await
            .as_deref(),
        Some("direct-id")
    );
    assert_eq!(
        register_jira(&client, pinned, "str-id", "token", CALLBACK, &signing)
            .await
            .as_deref(),
        Some("str-hook")
    );
    unregister_jira(&client, Some("http://[::1"), "cloud", "token", "17").await;
    assert!(
        resolve_zoho_org_id(&client, pinned, "https://fail.zoho.example", "bad-token")
            .await
            .is_none()
    );
    assert!(
        register_zoho(
            &client,
            pinned,
            "https://fail.zoho.example",
            "99",
            "token",
            CALLBACK,
            &signing
        )
        .await
        .is_none()
    );
    assert!(
        resolve_linear_org_id(&client, Some("http://127.0.0.1:1"), "token")
            .await
            .is_none()
    );
    vendor.abort();
    Ok(())
}

#[tokio::test]
async fn registrations_return_none_when_vendor_is_unreachable()
-> Result<(), Box<dyn std::error::Error>> {
    #[expect(
        clippy::disallowed_methods,
        reason = "fixture requests go only to an unbound loopback port"
    )]
    let client = reqwest::Client::builder().no_proxy().build()?;
    let signing = SecretString::new("signing".to_owned());
    let api = "https://desk.zoho.example";
    assert!(
        register_jira(
            &client,
            Some("http://127.0.0.1:1"),
            "cloud",
            "token",
            CALLBACK,
            &signing
        )
        .await
        .is_none()
    );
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
            CALLBACK,
            &signing
        )
        .await
        .is_none()
    );
    assert_eq!(
        afd_connector::webhook_reg::webhook_secret_key(Provider::Zoho),
        Some("zoho-webhook-secret")
    );
    Ok(())
}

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
    let signing = SecretString::new("signing".to_owned());
    let pinned = Some(origin.as_str());
    assert!(
        register_jira(&client, pinned, "bad-json", "token", CALLBACK, &signing)
            .await
            .is_none()
    );
    assert!(
        register_jira(&client, pinned, "truncated", "token", CALLBACK, &signing)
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

const CALLBACK: &str = "https://app.example.com/events";

fn vendor_routes(receipt: Arc<AtomicBool>) -> Router {
    let jira = post(async |headers: HeaderMap, Json(body): Json<Value>| {
        assert_eq!(
            headers.get("authorization").and_then(|h| h.to_str().ok()),
            Some("Bearer token")
        );
        assert_eq!(body.get("url"), Some(&json!(CALLBACK)));
        assert_eq!(body.get("secret"), Some(&json!("signing")));
        assert_eq!(
            body.pointer("/webhooks/0/events"),
            Some(&json!(["jira:issue_created", "comment_created"]))
        );
        assert_eq!(
            body.pointer("/webhooks/0/jqlFilter"),
            Some(&json!("issuetype != \"__agentsfleet_none__\""))
        );
        Json(json!({"webhookRegistrationResult":[{"createdWebhookId":17}]}))
    })
    .delete(async move |Json(body): Json<Value>| {
        assert_eq!(body.get("webhookIds"), Some(&json!([17])));
        receipt.store(true, Ordering::SeqCst);
        StatusCode::NO_CONTENT
    });
    Router::new()
        .route("/ex/jira/cloud/rest/api/3/webhook", jira)
        .route(
            "/ex/jira/rejected/rest/api/3/webhook",
            post(async || {
                Json(json!({"webhookRegistrationResult":[{"errors":["jqlFilter invalid"]}]}))
            }),
        )
        .route(
            "/ex/jira/direct/rest/api/3/webhook",
            post(async || Json(json!({"id":"direct-id"}))),
        )
        .route(
            "/ex/jira/str-id/rest/api/3/webhook",
            post(async || {
                Json(json!({"webhookRegistrationResult":[{"createdWebhookId":"str-hook"}]}))
            }),
        )
        .route(
            "/api/v1/organizations",
            get(async |headers: HeaderMap| {
                if headers.get("authorization").and_then(|h| h.to_str().ok())
                    == Some("Zoho-oauthtoken token")
                    && headers.get("host").and_then(|h| h.to_str().ok()).is_some()
                {
                    (StatusCode::OK, Json(json!({"data":[{"id":42}]})))
                } else {
                    (StatusCode::BAD_GATEWAY, Json(json!({})))
                }
            }),
        )
        .route(
            "/api/v1/webhooks",
            post(async |headers: HeaderMap, Json(body): Json<Value>| {
                if headers.get("orgId").and_then(|h| h.to_str().ok()) == Some("99") {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({"errorCode":"UNPROCESSABLE_ENTITY","message":"bad field"})),
                    );
                }
                assert_eq!(
                    headers.get("orgId").and_then(|h| h.to_str().ok()),
                    Some("42")
                );
                assert_eq!(
                    headers.get("authorization").and_then(|h| h.to_str().ok()),
                    Some("Zoho-oauthtoken token")
                );
                assert_eq!(body.get("url"), Some(&json!(CALLBACK)));
                assert_eq!(body.get("includeEventsFrom"), Some(&json!(["AUTOMATION"])));
                assert_eq!(body.get("secret"), Some(&json!("signing")));
                (StatusCode::OK, Json(json!({"id":"zoho-hook"})))
            }),
        )
        .route(
            "/graphql",
            post(async |Json(body): Json<Value>| {
                assert!(
                    body.get("query")
                        .and_then(Value::as_str)
                        .is_some_and(|q| q.contains("organization"))
                );
                Json(json!({"data":{"viewer":{"organization":{"id":"linear-team"}}}}))
            }),
        )
}
