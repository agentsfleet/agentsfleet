use serde_json::json;

use super::token_url;
use crate::provider::Provider;
use crate::registry::catalogue::Flow;
use crate::registry::test_apps::{native_entry, read, with};

/// A code is redeemed where the row says, except that Zoho's follows the region
/// its callback names, or the United States when it names none.
#[test]
fn a_code_is_redeemed_at_the_listed_address_or_the_region_zoho_names() {
    let listed = "https://accounts.example.com/token";
    let united_states = "https://accounts.zoho.com/oauth/v2/token";
    for (provider, location, address) in [
        (Provider::Zoho, None, united_states),
        (Provider::Zoho, Some("mars"), united_states),
        (
            Provider::Zoho,
            Some("eu"),
            "https://accounts.zoho.eu/oauth/v2/token",
        ),
        (Provider::Slack, Some("eu"), listed),
        (Provider::GitHub, None, listed),
        (Provider::Jira, Some("eu"), listed),
        (Provider::Linear, Some("eu"), listed),
    ] {
        let app = read(with(native_entry(provider), &json!({"token_url": listed})));
        let Some(Flow::Oauth2(flow)) = app.map(|app| &app.flow) else {
            unreachable!("{provider} signs in");
        };
        assert_eq!(
            token_url(provider, flow, location),
            address,
            "`{provider}` with {location:?}",
        );
    }
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "test fixture builds loopback client and asserts preconditions"
)]
fn unreachable_connectors(origin: String) -> crate::connect::Apps {
    use af_crypto::entropy::Entropy;
    use afd_vault::Vault;

    let env = af_core::env::MapEnv::from_pairs([
        (
            afd_db::DbRole::Api.url_knob(),
            "postgres://agentsfleet:agentsfleet@127.0.0.1:1/agentsfleetdb?sslmode=disable",
        ),
        (afd_db::config::ACQUIRE_TIMEOUT_KNOB, "50"),
    ]);
    let pool = afd_db::PoolConfig::resolve(&env, afd_db::DbRole::Api).expect("pool config");
    let db = afd_db::Db::unreachable(&pool);
    let kek = std::sync::Arc::new(af_crypto::secret::Kek::from_bytes([7_u8; 32]));
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    crate::connect::Apps::new(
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
        webhook_url: "https://api.example/v1/apps/zoho/events".into(),
    };
    unreachable_connectors(origin)
        .finish_pending_webhook(&workspace, &registrar)
        .await;
    server.abort();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let events = capture.events();
    let logged = events
        .iter()
        .find(|ev| ev.field("event") == Some("app_webhook_id_persist_failed"))
        .expect("must emit app_webhook_id_persist_failed event");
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
        webhook_url: "https://api.example/v1/apps/zoho/events".into(),
    };
    let connectors = unreachable_connectors(origin.clone());
    registrar
        .unregister(&connectors.client, Some(&origin), "zoho-hook-99")
        .await;
    server.abort();
    assert!(deleted.load(Ordering::SeqCst));
    Ok(())
}
