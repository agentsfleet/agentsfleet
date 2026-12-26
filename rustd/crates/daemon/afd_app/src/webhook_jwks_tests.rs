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

fn toggleable_jwks_router(hits: Arc<AtomicUsize>, fail_now: Arc<AtomicBool>) -> Router {
    let k1 = jwks_json("kid-1");
    Router::new().route(
        "/.well-known/jwks.json",
        get(move || {
            let (h, f, body) = (Arc::clone(&hits), Arc::clone(&fail_now), k1.clone());
            async move {
                h.fetch_add(1, Ordering::SeqCst);
                if f.load(Ordering::SeqCst) {
                    (StatusCode::BAD_GATEWAY, String::new())
                } else {
                    (StatusCode::OK, body)
                }
            }
        }),
    )
}

#[tokio::test]
async fn cooldown_blocks_forged_kid_storm_across_success_and_failure() {
    let (hits, fail_now) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (origin, server) = bind_router(toggleable_jwks_router(
        Arc::clone(&hits),
        Arc::clone(&fail_now),
    ))
    .await;
    let url = "https://desk.zoho.com/.well-known/jwks.json";

    // Warm cache: 30s cooldown suppresses forged-kid refetches after success.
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

    // Cold cache with failing upstream: 30s attempt cooldown suppresses repeated 502s.
    fail_now.store(true, Ordering::SeqCst);
    let cold = HttpWebhookJwks::new(test_client(), Some(origin));
    assert_eq!(
        cold.fetch(url, false).await.expect_err("502"),
        JwksFetchError::HttpStatus(502)
    );
    assert_eq!(
        cold.fetch(url, true).await.expect_err("cached 502"),
        JwksFetchError::HttpStatus(502)
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn retains_last_confirmed_keys_when_refresh_fails_and_throttles_retries() {
    let (hits, fail_now) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (origin, server) = bind_router(toggleable_jwks_router(
        Arc::clone(&hits),
        Arc::clone(&fail_now),
    ))
    .await;
    let url = "https://desk.zoho.com/.well-known/jwks.json";

    let fetcher = HttpWebhookJwks::with_refresh_interval(
        test_client(),
        Some(origin),
        Duration::from_millis(25),
    );
    assert!(
        fetcher
            .fetch(url, false)
            .await
            .expect("prime")
            .find("kid-1")
            .is_some()
    );
    tokio::time::sleep(Duration::from_millis(30)).await;
    fail_now.store(true, Ordering::SeqCst);
    // First refresh after cooldown fails upstream -> retains valid keys and stamps attempt.
    assert!(
        fetcher
            .fetch(url, true)
            .await
            .expect("retained")
            .find("kid-1")
            .is_some()
    );
    // Immediate forged-kid retry stays inside failed-attempt cooldown -> zero extra upstream hit.
    assert!(
        fetcher
            .fetch(url, true)
            .await
            .expect("throttled")
            .find("kid-1")
            .is_some()
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    server.abort();
}

/// A sender that publishes many keys is still read: 300 KiB is one small reply.
#[tokio::test]
async fn a_large_key_set_is_read() {
    let keys = format!("{}{}", jwks_json("kid-1"), " ".repeat(300 * 1024));
    let app = Router::new().route("/.well-known/jwks.json", get(async move || keys));
    let (origin, server) = bind_router(app).await;

    let fetched = HttpWebhookJwks::new(test_client(), Some(origin))
        .fetch("https://desk.zoho.com/.well-known/jwks.json", false)
        .await
        .expect("a large key set");

    assert!(fetched.find("kid-1").is_some());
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
    let cases = [
        (
            origin.clone(),
            "/status-500",
            JwksFetchError::HttpStatus(502),
        ),
        (origin.clone(), "/bad-json", JwksFetchError::InvalidKeySet),
        (origin, "/oversized", JwksFetchError::BodyTooLarge),
        (
            "not a url".into(),
            "/.well-known/jwks.json",
            JwksFetchError::InvalidUrl,
        ),
        (
            "http://127.0.0.1:1".into(),
            "/.well-known/jwks.json",
            JwksFetchError::Transport,
        ),
    ];
    for (pin, suffix, expected) in cases {
        let fetcher = HttpWebhookJwks::new(client.clone(), Some(pin));
        let url = format!("https://desk.zoho.com{suffix}");
        let err = fetcher.fetch(&url, false).await.expect_err("must fail");
        assert_eq!(err, expected);
        assert_ne!(err.to_string(), "");
    }
    server.abort();
}

#[tokio::test]
async fn rejects_truncated_body_stream_as_transport_error() {
    use tokio::io::AsyncWriteExt as _;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\n\r\n{\"keys\":")
                .await
                .expect("write truncated body");
            sock.shutdown().await.expect("shutdown socket");
        }
    });
    let fetcher = HttpWebhookJwks::new(test_client(), Some(origin));
    let err = fetcher
        .fetch("https://desk.zoho.com/.well-known/jwks.json", false)
        .await
        .expect_err("truncated body must fail");
    assert_eq!(err, JwksFetchError::Transport);
    server.abort();
}
