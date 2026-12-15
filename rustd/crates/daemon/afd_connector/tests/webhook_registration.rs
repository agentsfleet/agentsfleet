//! The provider's registration ID is retained only after it accepts the subscription.
#![cfg(feature = "test-util")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_crypto::secret::SecretString;
use afd_connector::Provider;
use afd_connector::webhook_reg::{
    register_jira, register_zoho, resolve_linear_org_id, resolve_zoho_org_id, unregister_jira,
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
    let (origin, vendor) = start_vendor_fixture(Arc::clone(&removed)).await?;
    let pinned = Some(origin.as_str());
    let client = loopback_client()?;
    let signing = SecretString::new("signing".to_owned());

    verify_jira_registrations(&client, pinned, &signing, &removed).await?;
    verify_zoho_registration(&client, pinned, &signing).await?;
    verify_linear_registration(&client, pinned).await?;
    vendor.abort();
    Ok(())
}

async fn start_vendor_fixture(
    removed: Arc<AtomicBool>,
) -> Result<(String, tokio::task::JoinHandle<std::io::Result<()>>), Box<dyn std::error::Error>> {
    let app = vendor_routes(removed);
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
    signing: &SecretString,
    removed: &AtomicBool,
) -> Result<(), Box<dyn std::error::Error>> {
    let jira_id = register_jira(client, pinned, "cloud", "token", CALLBACK, signing)
        .await
        .ok_or("Jira registration")?;
    assert_eq!(jira_id, "17");
    unregister_jira(client, pinned, "cloud", "token", &jira_id).await;
    assert!(removed.load(Ordering::SeqCst));
    let capture = af_core::test_util::trace::Capture::install();
    assert!(
        register_jira(client, pinned, "rejected", "token", CALLBACK, signing)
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
        register_jira(client, pinned, "unknown", "token", CALLBACK, signing)
            .await
            .is_none()
    );
    assert_eq!(
        register_jira(client, pinned, "direct", "token", CALLBACK, signing)
            .await
            .as_deref(),
        Some("direct-id")
    );
    assert_eq!(
        register_jira(client, pinned, "str-id", "token", CALLBACK, signing)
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
    signing: &SecretString,
) -> Result<(), Box<dyn std::error::Error>> {
    let api = "https://desk.zoho.example";
    let org = resolve_zoho_org_id(client, pinned, api, "token")
        .await
        .ok_or("Zoho organization")?;
    assert_eq!(org, "42");
    assert_eq!(
        register_zoho(client, pinned, api, &org, "token", CALLBACK, signing)
            .await
            .as_deref(),
        Some("zoho-hook")
    );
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
            signing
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

const CALLBACK: &str = "https://app.example.com/events";

fn jira_route(receipt: Arc<AtomicBool>) -> axum::routing::MethodRouter {
    post(async |headers: HeaderMap, Json(body): Json<Value>| {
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
    })
}

fn zoho_routes() -> Router {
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
                assert_eq!(body.get("secret"), Some(&json!("signing")));
                (StatusCode::OK, Json(json!({"id":"zoho-hook"})))
            }),
        )
}

fn vendor_routes(receipt: Arc<AtomicBool>) -> Router {
    Router::new()
        .route("/ex/jira/cloud/rest/api/3/webhook", jira_route(receipt))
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
        .merge(zoho_routes())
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
