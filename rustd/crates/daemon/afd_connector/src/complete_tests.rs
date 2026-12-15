use crate::complete::token_endpoint;
use crate::provider::Provider;

/// Zoho's endpoint follows the callback's data centre; nobody else's does.
///
/// The load-bearing half is the second assertion: a code issued in Europe
/// and redeemed at the US accounts server fails `invalid_grant`, and the
/// person sees a connect that simply does not work in one region.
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

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    reason = "test asserts setup preconditions by panicking"
)]
#[tokio::test]
async fn pending_webhook_persist_failure_is_logged_without_panicking() {
    use af_core::id::Uuid7;
    use af_crypto::entropy::Entropy;
    use af_crypto::secret::SecretString;
    use afd_vault::Vault;
    use axum::{Json, Router, routing::post};
    use serde_json::json;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let app = Router::new().route(
        "/api/v1/webhooks",
        post(async || Json(json!({"id":"hook-err"}))),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    let env = af_core::env::MapEnv::from_pairs([(
        afd_db::DbRole::Api.url_knob(),
        "postgres://agentsfleet:agentsfleet@127.0.0.1:1/agentsfleetdb?sslmode=disable",
    )]);
    let pool = afd_db::PoolConfig::resolve(&env, afd_db::DbRole::Api).expect("pool config");
    let db = afd_db::Db::unreachable(&pool);
    let kek = std::sync::Arc::new(af_crypto::secret::Kek::from_bytes([7_u8; 32]));
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    #[expect(
        clippy::disallowed_methods,
        reason = "test client dials only the loopback fixture"
    )]
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let connectors = crate::connect::Connectors::new(
        crate::app::PlatformApp::new(vault.clone()),
        crate::grant::Grants::new(vault, db.clone(), Entropy::new()),
        crate::exchange::Exchange::new(client.clone()).pointed_at(origin),
        client,
        db,
        Entropy::new(),
    );
    let workspace = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid");
    connectors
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
}
