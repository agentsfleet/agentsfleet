#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "unit tests bind loopback fixtures and assert preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use af_crypto::signature::testing::Rs256Signer;
use axum::{Router, http::StatusCode, routing::get};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use tokio::sync::Barrier;

use super::{HttpWebhookJwks, JwksFetchError, MAX_JWKS_BYTES, WebhookJwks as _};

fn jwks_json(kid: &str) -> String {
    let (modulus, exponent) = Rs256Signer::generate().public_components();
    let n = URL_SAFE_NO_PAD.encode(modulus);
    let e = URL_SAFE_NO_PAD.encode(exponent);
    format!(
        r#"{{"keys":[{{"kty":"RSA","use":"sig","alg":"RS256","kid":"{kid}","n":"{n}","e":"{e}"}}]}}"#
    )
}

async fn bind_router(app: Router) -> (String, tokio::task::JoinHandle<std::io::Result<()>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    (origin, server)
}

fn test_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
}

#[tokio::test]
async fn caches_rotates_and_coalesces_concurrent_fetches() {
    let hits = Arc::new(AtomicUsize::new(0));
    let (k1, k2) = (jwks_json("kid-1"), jwks_json("kid-2"));
    let hits_ok = Arc::clone(&hits);
    let app = Router::new().route(
        "/.well-known/jwks.json",
        get(move || {
            let (hits, first, second) = (Arc::clone(&hits_ok), k1.clone(), k2.clone());
            async move {
                if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                    first
                } else {
                    second
                }
            }
        }),
    );
    let (origin, server) = bind_router(app).await;
    let fetcher = Arc::new(HttpWebhookJwks::with_refresh_interval(
        test_client(),
        Some(origin),
        Duration::ZERO,
    ));
    assert!(format!("{fetcher:?}").contains("HttpWebhookJwks"));
    let url = "https://desk.zoho.com/.well-known/jwks.json";
    let barrier = Arc::new(Barrier::new(4));
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let (f, b) = (Arc::clone(&fetcher), Arc::clone(&barrier));
        tasks.push(tokio::spawn(async move {
            b.wait().await;
            f.fetch(url, false).await.expect("coalesced fetch")
        }));
    }
    for task in tasks {
        assert!(task.await.expect("join").find("kid-1").is_some());
    }
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let rotated = fetcher.fetch(url, true).await.expect("rotated fetch");
    assert!(rotated.find("kid-2").is_some());
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn cooldown_blocks_forged_kid_storm_and_retains_cache_on_refresh_fault() {
    let hits = Arc::new(AtomicUsize::new(0));
    let fail_now = Arc::new(AtomicBool::new(false));
    let k1 = jwks_json("kid-1");
    let (h, f) = (Arc::clone(&hits), Arc::clone(&fail_now));
    let app = Router::new().route(
        "/.well-known/jwks.json",
        get(move || {
            let (h, f, body) = (Arc::clone(&h), Arc::clone(&f), k1.clone());
            async move {
                h.fetch_add(1, Ordering::SeqCst);
                if f.load(Ordering::SeqCst) {
                    (StatusCode::BAD_GATEWAY, String::new())
                } else {
                    (StatusCode::OK, body)
                }
            }
        }),
    );
    let (origin, server) = bind_router(app).await;
    let url = "https://desk.zoho.com/.well-known/jwks.json";

    // Default 30s cooldown serves cached keys without refetching on forged kid flood.
    let guarded = HttpWebhookJwks::new(test_client(), Some(origin.clone()));
    assert!(
        guarded
            .fetch(url, false)
            .await
            .expect("prime")
            .find("kid-1")
            .is_some()
    );
    assert!(
        guarded
            .fetch(url, true)
            .await
            .expect("cooldown")
            .find("kid-1")
            .is_some()
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Zero cooldown triggers refresh; when upstream fails, last valid key set is retained.
    let uncooled =
        HttpWebhookJwks::with_refresh_interval(test_client(), Some(origin), Duration::ZERO);
    assert!(
        uncooled
            .fetch(url, false)
            .await
            .expect("prime2")
            .find("kid-1")
            .is_some()
    );
    fail_now.store(true, Ordering::SeqCst);
    assert!(
        uncooled
            .fetch(url, true)
            .await
            .expect("retained")
            .find("kid-1")
            .is_some()
    );
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    server.abort();
}

#[tokio::test]
async fn rejects_status_parse_oversized_invalid_url_and_transport_faults() {
    let app = Router::new()
        .route("/status-500", get(async || StatusCode::BAD_GATEWAY))
        .route("/bad-json", get(async || "not-json"))
        .route("/oversized", get(async || "x".repeat(MAX_JWKS_BYTES + 16)));
    let (origin, server) = bind_router(app).await;
    let client = test_client();
    let fetcher = HttpWebhookJwks::new(client.clone(), Some(origin));

    assert_eq!(
        fetcher
            .fetch("https://desk.zoho.com/status-500", false)
            .await
            .expect_err("502 must fail"),
        JwksFetchError::HttpStatus(502)
    );
    assert_eq!(
        fetcher
            .fetch("https://desk.zoho.com/bad-json", false)
            .await
            .expect_err("bad json must fail"),
        JwksFetchError::InvalidKeySet
    );
    assert_eq!(
        fetcher
            .fetch("https://desk.zoho.com/oversized", false)
            .await
            .expect_err("oversized body must fail"),
        JwksFetchError::BodyTooLarge
    );
    let bad_pin = HttpWebhookJwks::new(client.clone(), Some("not a url".into()));
    assert_eq!(
        bad_pin
            .fetch("https://desk.zoho.com/.well-known/jwks.json", false)
            .await
            .expect_err("bad pin must fail"),
        JwksFetchError::InvalidUrl
    );
    let unreachable = HttpWebhookJwks::new(client, Some("http://127.0.0.1:1".into()));
    assert_eq!(
        unreachable
            .fetch("https://desk.zoho.com/.well-known/jwks.json", false)
            .await
            .expect_err("unreachable must fail"),
        JwksFetchError::Transport
    );
    for err in [
        JwksFetchError::InvalidUrl,
        JwksFetchError::Transport,
        JwksFetchError::HttpStatus(502),
        JwksFetchError::BodyTooLarge,
        JwksFetchError::InvalidKeySet,
    ] {
        assert_ne!(err.to_string(), "");
    }
    server.abort();
}
