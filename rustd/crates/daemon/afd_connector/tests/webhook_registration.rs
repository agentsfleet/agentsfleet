//! The provider's registration ID is retained only after it accepts the subscription.
#![cfg(feature = "test-util")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_crypto::secret::SecretString;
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
        register_jira(&client, pinned, "unknown", "token", CALLBACK, &signing)
            .await
            .is_none()
    );
    vendor.abort();
    Ok(())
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
            "/api/v1/organizations",
            get(async || Json(json!({"data":[{"id":42}]}))),
        )
        .route(
            "/api/v1/webhooks",
            post(async |headers: HeaderMap, Json(body): Json<Value>| {
                assert_eq!(
                    headers.get("orgId").and_then(|h| h.to_str().ok()),
                    Some("42")
                );
                assert_eq!(
                    headers.get("authorization").and_then(|h| h.to_str().ok()),
                    Some("Zoho-oauthtoken token")
                );
                assert_eq!(body.get("url"), Some(&json!(CALLBACK)));
                assert_eq!(body.get("secret"), Some(&json!("signing")));
                Json(json!({"id":"zoho-hook"}))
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
