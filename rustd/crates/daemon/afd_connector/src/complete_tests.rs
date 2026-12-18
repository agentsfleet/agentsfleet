use super::token_endpoint;
use crate::provider::Provider;
use crate::registry::Archetype;

/// Zoho's endpoint follows the callback's data centre; nobody else's does.
#[test]
fn only_zoho_redeems_at_a_per_callback_endpoint() {
    assert_eq!(
        token_endpoint(Provider::Zoho, Some("eu")).as_deref(),
        Some("https://accounts.zoho.eu/oauth/v2/token"),
    );
    assert_eq!(
        token_endpoint(Provider::Zoho, None).as_deref(),
        Some("https://accounts.zoho.com/oauth/v2/token"),
    );

    for provider in [Provider::Slack, Provider::Jira, Provider::Linear] {
        assert_eq!(
            token_endpoint(provider, Some("eu")),
            token_endpoint(provider, None),
            "`{provider}` has one token endpoint",
        );
    }
}

/// Every exchange provider resolves to an HTTPS endpoint; subscription providers have none.
#[test]
fn every_provider_redeems_somewhere() {
    for provider in Provider::ALL.iter().copied() {
        match provider.archetype() {
            Archetype::Oauth2(_) | Archetype::AppInstall(_) => assert!(
                token_endpoint(provider, None)
                    .is_some_and(|url| url.starts_with("https://")),
                "`{provider}` redeems nowhere",
            ),
            Archetype::Subscription(_) => assert_eq!(token_endpoint(provider, None), None),
        }
    }
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "test fixture builds loopback client and asserts preconditions"
)]
fn unreachable_connectors(origin: String) -> crate::connect::Connectors {
    use af_crypto::entropy::Entropy;
    use afd_vault::Vault;

    let env = af_core::env::MapEnv::from_pairs([(
        afd_db::DbRole::Api.url_knob(),
        "postgres://agentsfleet:agentsfleet@127.0.0.1:1/agentsfleetdb?sslmode=disable",
    )]);
    let pool = afd_db::PoolConfig::resolve(&env, afd_db::DbRole::Api).expect("pool config");
    let db = afd_db::Db::unreachable(&pool);
    let kek = std::sync::Arc::new(af_crypto::secret::Kek::from_bytes([7_u8; 32]));
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    crate::connect::Connectors::new(
        crate::app::PlatformApp::new(vault.clone()),
        crate::grant::Grants::new(vault, db.clone(), Entropy::new()),
        crate::exchange::Exchange::new(client.clone()).pointed_at(origin),
        client,
        db,
        Entropy::new(),
    )
}

#[cfg(feature = "test-util")]
#[expect(clippy::expect_used, reason = "test fixture binds loopback port")]
async fn start_zoho_webhook_mock() -> (
    String,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinHandle<std::io::Result<()>>,
) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::{Json, Router, routing::post};
    use serde_json::json;

    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let app = Router::new().route(
        "/api/v1/webhooks",
        post(move || {
            let seen = Arc::clone(&seen);
            async move {
                seen.fetch_add(1, Ordering::SeqCst);
                Json(json!({"id":"hook-err"}))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    (origin, calls, server)
}

#[cfg(feature = "test-util")]
#[expect(clippy::expect_used, reason = "test asserts invariants")]
#[tokio::test]
async fn pending_webhook_persist_failure_is_logged_without_panicking() {
    use std::sync::atomic::Ordering;

    use af_core::id::Uuid7;
    use af_core::test_util::trace::Capture;
    use af_crypto::secret::SecretString;

    let (origin, calls, server) = start_zoho_webhook_mock().await;
    let capture = Capture::install();
    let workspace = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid");
    let registrar = crate::webhook_registrar::ZohoWebhookRegistrar {
        desk_base: "https://desk.zoho.example".into(),
        org_id: "42".into(),
        access_token: SecretString::new("tok".into()),
        webhook_url: "https://api.example/v1/connectors/zoho/events".into(),
    };
    unreachable_connectors(origin)
        .finish_pending_webhook(&workspace, &registrar)
        .await;
    server.abort();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let events = capture.events();
    let logged = events
        .iter()
        .find(|ev| ev.field("event") == Some("connector_webhook_id_persist_failed"))
        .expect("must emit connector_webhook_id_persist_failed event");
    assert_eq!(logged.field("provider"), Some("zoho"));
    assert!(logged.field("error_code").is_some());
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn zoho_orphan_webhook_cleanup_calls_delete_endpoint()
-> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use af_crypto::secret::SecretString;
    use axum::{Router, http::StatusCode, routing::delete};

    use crate::WebhookRegistrar as _;

    let deleted = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&deleted);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let app = Router::new().route(
        "/api/v1/webhooks/zoho-hook-99",
        delete(move || {
            let seen = Arc::clone(&seen);
            async move {
                seen.store(true, Ordering::SeqCst);
                StatusCode::NO_CONTENT
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    let registrar = crate::webhook_registrar::ZohoWebhookRegistrar {
        desk_base: "https://desk.zoho.example".into(),
        org_id: "42".into(),
        access_token: SecretString::new("tok".into()),
        webhook_url: "https://api.example/v1/connectors/zoho/events".into(),
    };
    let connectors = unreachable_connectors(origin.clone());
    registrar
        .unregister(&connectors.client, Some(&origin), "zoho-hook-99")
        .await;
    server.abort();
    assert!(deleted.load(Ordering::SeqCst));
    Ok(())
}
