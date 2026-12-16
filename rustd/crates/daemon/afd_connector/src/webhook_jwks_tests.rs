#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "unit tests bind loopback fixtures and assert preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_crypto::signature::testing::Rs256Signer;
use axum::{Router, http::StatusCode, routing::get};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::{HttpWebhookJwks, MAX_JWKS_BYTES, WebhookJwks as _};

fn jwks_json(kid: &str) -> String {
    let (modulus, exponent) = Rs256Signer::generate().public_components();
    let n = URL_SAFE_NO_PAD.encode(modulus);
    let e = URL_SAFE_NO_PAD.encode(exponent);
    format!(
        r#"{{"keys":[{{"kty":"RSA","use":"sig","alg":"RS256","kid":"{kid}","n":"{n}","e":"{e}"}}]}}"#
    )
}

#[tokio::test]
async fn http_webhook_jwks_caches_refreshes_and_rejects_faults() {
    let hits = Arc::new(AtomicUsize::new(0));
    let k1 = jwks_json("kid-1");
    let k2 = jwks_json("kid-2");
    let hits_ok = Arc::clone(&hits);

    let app = Router::new()
        .route(
            "/.well-known/jwks.json",
            get(move || {
                let hits = Arc::clone(&hits_ok);
                let first = k1.clone();
                let second = k2.clone();
                async move {
                    if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                        first
                    } else {
                        second
                    }
                }
            }),
        )
        .route("/status-500", get(async || StatusCode::BAD_GATEWAY))
        .route("/bad-json", get(async || "not-json"))
        .route("/oversized", get(async || "x".repeat(MAX_JWKS_BYTES + 16)));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let fetcher = HttpWebhookJwks::new(client.clone(), Some(origin));
    assert!(format!("{fetcher:?}").contains("HttpWebhookJwks"));

    let url = "https://desk.zoho.com/.well-known/jwks.json";
    let first = fetcher.fetch(url, false).await.expect("first fetch");
    assert!(first.find("kid-1").is_some());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Second read serves from cache without hitting upstream.
    let cached = fetcher.fetch(url, false).await.expect("cached fetch");
    assert!(cached.find("kid-1").is_some());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Forced refresh reloads the rotated key set.
    let rotated = fetcher.fetch(url, true).await.expect("refreshed fetch");
    assert!(rotated.find("kid-2").is_some());
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    assert!(
        fetcher
            .fetch("https://desk.zoho.com/status-500", false)
            .await
            .is_none()
    );
    assert!(
        fetcher
            .fetch("https://desk.zoho.com/bad-json", false)
            .await
            .is_none()
    );
    assert!(
        fetcher
            .fetch("https://desk.zoho.com/oversized", false)
            .await
            .is_none()
    );
    assert!(fetcher.fetch("not a url", false).await.is_none());

    let unreachable = HttpWebhookJwks::new(client, Some("http://127.0.0.1:1".into()));
    assert!(unreachable.fetch(url, false).await.is_none());

    server.abort();
}
