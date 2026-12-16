//! Dynamic webhook registration, refresh, and cleanup against loopback vendor fixtures.
#![cfg(feature = "test-util")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use afd_connector::Provider;
use afd_connector::webhook_reg::{
    refresh_jira, register_jira, register_zoho, resolve_linear_org_id, resolve_zoho_org_id,
    unregister_jira, unregister_zoho,
};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post, put},
};
use serde_json::{Value, json};

#[tokio::test]
async fn registrations_use_vendor_specific_accounts_and_acknowledged_ids()
-> Result<(), Box<dyn std::error::Error>> {
    let jira_removed = Arc::new(AtomicBool::new(false));
    let zoho_removed = Arc::new(AtomicBool::new(false));
    let (origin, vendor) =
        start_vendor_fixture(Arc::clone(&jira_removed), Arc::clone(&zoho_removed)).await?;
    let pinned = Some(origin.as_str());
    let client = loopback_client()?;

    verify_jira_registrations(&client, pinned, &jira_removed).await?;
    verify_zoho_registration(&client, pinned, &zoho_removed).await?;
    verify_linear_registration(&client, pinned).await?;
    vendor.abort();
    Ok(())
}

async fn start_vendor_fixture(
    jira_removed: Arc<AtomicBool>,
    zoho_removed: Arc<AtomicBool>,
) -> Result<(String, tokio::task::JoinHandle<std::io::Result<()>>), Box<dyn std::error::Error>> {
    let app = vendor_routes(jira_removed, zoho_removed);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let vendor = tokio::spawn(async move { axum::serve(listener, app).await });
    Ok((origin, vendor))
}

#[expect(
    clippy::disallowed_methods,
    reason = "fixture requests go only to the loopback vendor"
)]
fn loopback_client() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder().no_proxy().build()
}

#[expect(
    clippy::future_not_send,
    reason = "thread-local trace Capture lives across `.await`; one thread polls it"
)]
async fn verify_jira_registrations(
    client: &reqwest::Client,
    pinned: Option<&str>,
    removed: &AtomicBool,
) -> Result<(), Box<dyn std::error::Error>> {
    let jira_id = register_jira(client, pinned, "cloud", "token", CALLBACK)
        .await
        .ok_or("Jira registration")?;
    assert_eq!(jira_id, "17");
    assert!(refresh_jira(client, pinned, "cloud", "token", &jira_id).await);
    assert!(!refresh_jira(client, pinned, "rejected", "token", &jira_id).await);
    assert!(!refresh_jira(client, Some("http://[::1"), "cloud", "token", &jira_id).await);
    unregister_jira(client, pinned, "cloud", "token", &jira_id).await;
    assert!(removed.load(Ordering::SeqCst));
    let capture = af_core::test_util::trace::Capture::install();
    assert!(
        register_jira(client, pinned, "rejected", "token", CALLBACK)
            .await
            .is_none()
    );
    assert!(
        capture
            .events()
            .iter()
            .any(|ev| ev.field("event") == Some("connector_webhook_registration_rejected"))
    );
    drop(capture);
    assert!(
        register_jira(client, pinned, "unknown", "token", CALLBACK)
            .await
            .is_none()
    );
    assert_eq!(
        register_jira(client, pinned, "direct", "token", CALLBACK)
            .await
            .as_deref(),
        Some("direct-id")
    );
    assert_eq!(
        register_jira(client, pinned, "str-id", "token", CALLBACK)
            .await
            .as_deref(),
        Some("str-hook")
    );
    unregister_jira(client, Some("http://[::1"), "cloud", "token", "17").await;
    Ok(())
}

#[expect(
    clippy::future_not_send,
    reason = "thread-local trace Capture lives across `.await`; one thread polls it"
)]
async fn verify_zoho_registration(
    client: &reqwest::Client,
    pinned: Option<&str>,
    removed: &AtomicBool,
) -> Result<(), Box<dyn std::error::Error>> {
    let api = "https://desk.zoho.example";
    let org = resolve_zoho_org_id(client, pinned, api, "token")
        .await
        .ok_or("Zoho organization")?;
    assert_eq!(org, "42");
    let hook = register_zoho(client, pinned, api, &org, "token", CALLBACK)
        .await
        .ok_or("Zoho registration")?;
    assert_eq!(hook, "zoho-hook");
    unregister_zoho(client, pinned, api, &org, "token", &hook).await;
    assert!(removed.load(Ordering::SeqCst));
    unregister_zoho(client, Some("http://[::1"), api, &org, "token", &hook).await;
    assert!(
        resolve_zoho_org_id(client, pinned, "https://fail.zoho.example", "bad-token")
            .await
            .is_none()
    );
    let capture = af_core::test_util::trace::Capture::install();
    assert!(
        register_zoho(
            client,
            pinned,
            "https://fail.zoho.example",
            "99",
            "token",
            CALLBACK,
        )
        .await
        .is_none()
    );
    let skipped = capture
        .events()
        .into_iter()
        .find(|ev| ev.field("event") == Some("connector_webhook_registration_skipped"))
        .ok_or("expected skipped event")?;
    assert_eq!(
        skipped.field("vendor_error_code"),
        Some("UNPROCESSABLE_ENTITY")
    );
    Ok(())
}

async fn verify_linear_registration(
    client: &reqwest::Client,
    pinned: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        resolve_linear_org_id(client, pinned, "token")
            .await
            .as_deref(),
        Some("linear-team")
    );
    assert!(
        resolve_linear_org_id(client, Some("http://127.0.0.1:1"), "token")
            .await
            .is_none()
    );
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

const CALLBACK: &str = "https://app.example.com/events";

fn jira_route(receipt: Arc<AtomicBool>) -> axum::routing::MethodRouter {
    post(async |headers: HeaderMap, Json(body): Json<Value>| {
        assert_eq!(
            headers.get("authorization").and_then(|h| h.to_str().ok()),
            Some("Bearer token")
        );
        assert_eq!(body.get("url"), Some(&json!(CALLBACK)));
        assert!(body.get("secret").is_none());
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
    })
}

fn zoho_routes(zoho_removed: Arc<AtomicBool>) -> Router {
    Router::new()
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
                assert!(body.get("secret").is_none());
                (StatusCode::OK, Json(json!({"id":"zoho-hook"})))
            }),
        )
        .route(
            "/api/v1/webhooks/zoho-hook",
            delete(async move |headers: HeaderMap| {
                assert_eq!(
                    headers.get("orgId").and_then(|h| h.to_str().ok()),
                    Some("42")
                );
                assert_eq!(
                    headers.get("authorization").and_then(|h| h.to_str().ok()),
                    Some("Zoho-oauthtoken token")
                );
                zoho_removed.store(true, Ordering::SeqCst);
                StatusCode::NO_CONTENT
            }),
        )
}

fn vendor_routes(jira_removed: Arc<AtomicBool>, zoho_removed: Arc<AtomicBool>) -> Router {
    Router::new()
        .route(
            "/ex/jira/cloud/rest/api/3/webhook",
            jira_route(jira_removed),
        )
        .route(
            "/ex/jira/cloud/rest/api/3/webhook/refresh",
            put(async |headers: HeaderMap, Json(body): Json<Value>| {
                assert_eq!(
                    headers.get("authorization").and_then(|h| h.to_str().ok()),
                    Some("Bearer token")
                );
                assert_eq!(body.get("webhookIds"), Some(&json!([17])));
                Json(json!({"expirationDate": "2027-01-15T00:00:00Z"}))
            }),
        )
        .route(
            "/ex/jira/rejected/rest/api/3/webhook/refresh",
            put(async || StatusCode::BAD_REQUEST),
        )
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
        .merge(zoho_routes(zoho_removed))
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
