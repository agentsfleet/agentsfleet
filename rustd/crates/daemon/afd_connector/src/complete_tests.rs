use crate::complete::token_endpoint;
use crate::provider::Provider;
use crate::webhook_reg::extract_vendor_error_code;

/// Zoho's endpoint follows the callback's data centre; nobody else's does.
#[test]
fn only_zoho_redeems_at_a_per_callback_endpoint() {
    assert_eq!(
        token_endpoint(Provider::Zoho, Some("eu")),
        "https://accounts.zoho.eu/oauth/v2/token",
    );
    assert_eq!(
        token_endpoint(Provider::Zoho, None),
        "https://accounts.zoho.com/oauth/v2/token",
    );

    for provider in [Provider::Slack, Provider::Jira, Provider::Linear] {
        assert_eq!(
            token_endpoint(provider, Some("eu")),
            token_endpoint(provider, None),
            "`{provider}` has one token endpoint",
        );
    }
}

/// Every provider resolves to an endpoint that is a URL.
#[test]
fn every_provider_redeems_somewhere() {
    for provider in Provider::ALL.iter().copied() {
        assert!(
            token_endpoint(provider, None).starts_with("https://"),
            "`{provider}` redeems nowhere",
        );
    }
}

/// Vendor error code extraction accepts `errorCode` / `code` tokens up to 64
/// ASCII identifier bytes and rejects oversized, non-JSON, or unsafe payloads.
#[test]
fn extract_vendor_error_code_handles_valid_and_rejected_bodies() {
    assert_eq!(
        extract_vendor_error_code(r#"{"errorCode":"UNPROCESSABLE_ENTITY"}"#).as_deref(),
        Some("UNPROCESSABLE_ENTITY"),
    );
    assert_eq!(
        extract_vendor_error_code(r#"{"code":"ERR-42.beta"}"#).as_deref(),
        Some("ERR-42.beta"),
    );
    let at_cap = format!(r#"{{"code":"{}"}}"#, "a".repeat(64));
    assert_eq!(
        extract_vendor_error_code(&at_cap).map(|s| s.len()),
        Some(64)
    );
    let over_cap = format!(r#"{{"code":"{}"}}"#, "a".repeat(65));
    assert_eq!(extract_vendor_error_code(&over_cap), None);
    assert_eq!(extract_vendor_error_code(r#"{"code":"has space"}"#), None);
    assert_eq!(extract_vendor_error_code(r#"{"code":"bad/slash"}"#), None);
    assert_eq!(extract_vendor_error_code("not-json"), None);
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
#[expect(clippy::expect_used, reason = "test asserts bind/addr invariants")]
#[tokio::test]
async fn pending_webhook_persist_failure_is_logged_without_panicking() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use af_core::id::Uuid7;
    use af_core::test_util::trace::Capture;
    use af_crypto::secret::SecretString;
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
    let capture = Capture::install();
    let workspace = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid");
    unreachable_connectors(origin)
        .finish_pending_webhook(
            &workspace,
            Provider::Zoho,
            crate::complete_oauth::PendingWebhook::Zoho {
                desk_base: "https://desk.zoho.example".into(),
                org_id: "42".into(),
                access_token: SecretString::new("tok".into()),
                webhook_url: "https://api.example/v1/connectors/zoho/events".into(),
                secret: SecretString::new("sec".into()),
            },
        )
        .await;
    server.abort();

    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "mock webhook POST must fire once"
    );
    let events = capture.events();
    let logged = events
        .iter()
        .find(|ev| ev.field("event") == Some("connector_webhook_id_persist_failed"))
        .expect("must emit connector_webhook_id_persist_failed event");
    assert_eq!(logged.field("provider"), Some("zoho"));
    assert!(
        logged.field("error_code").is_some(),
        "must log UZ error_code"
    );
}
