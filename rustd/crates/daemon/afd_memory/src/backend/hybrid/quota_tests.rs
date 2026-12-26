//! An account out of quota, met through the whole backend over a loopback
//! provider.
#![expect(
    clippy::expect_used,
    reason = "unit tests assert invariants by panicking"
)]

use af_core::id::Uuid7;
use af_secrets::Scrub;

use crate::backend::ScrubbedTurn;

/// A provider that refuses every call for quota, and how many calls it took.
async fn out_of_quota() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    const BODY: &str = r#"{"error":{"code":"insufficient_quota"}}"#;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let calls = std::sync::Arc::new(AtomicUsize::new(0));
    let counted = std::sync::Arc::clone(&calls);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            let mut request = [0_u8; 4096];
            drop(socket.read(&mut request).await);
            let length = BODY.len();
            let head = "HTTP/1.1 429 Too Many Requests\r\nConnection: close";
            let reply = format!("{head}\r\nContent-Length: {length}\r\n\r\n{BODY}");
            drop(socket.write_all(reply.as_bytes()).await);
        }
    });
    (format!("http://{address}/v1"), calls)
}

/// A key a test may change under a running backend.
#[derive(Debug)]
struct ChangingKey(std::sync::Mutex<&'static str>);

#[async_trait::async_trait]
impl super::HybridKeySource for ChangingKey {
    async fn api_key(&self) -> super::KeyLookup {
        let key = *self.0.lock().expect("fixture mutex is unpoisoned");
        super::KeyLookup::Configured(af_crypto::secret::SecretString::new(key.to_owned()))
    }
}

/// A backend asking the provider at `base_url` under `key`, over a database
/// that does not answer.
fn asking(base_url: String, key: &std::sync::Arc<ChangingKey>) -> super::PgHybridBackend {
    #[expect(clippy::disallowed_methods, reason = "loopback test client")]
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    super::PgHybridBackend::new(
        afd_db::test_util::unreachable_db(),
        af_crypto::entropy::Entropy::new(),
        client,
        super::HybridConfig {
            openai_base_url: base_url,
            llm_model: super::DEFAULT_LLM_MODEL.into(),
            embed_model: super::DEFAULT_EMBED_MODEL.into(),
        },
        std::sync::Arc::clone(key) as std::sync::Arc<dyn super::HybridKeySource>,
    )
}

/// One fleet's scope and a turn it settled.
fn settled_turn() -> (crate::backend::MemoryScope, ScrubbedTurn) {
    let id = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").expect("uuid7");
    let scope = crate::backend::MemoryScope {
        workspace_id: id.clone(),
        fleet_id: id.clone(),
        include_shared: false,
    };
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let said = "Staging is eu-west.".into();
    (
        scope,
        ScrubbedTurn::scrub(id, &scrub, said, String::new(), false),
    )
}

// Value: protects=an account with no credit is asked once, not on every turn
// and search, and a new key is tried at once; fails_when=a call goes out during
// the cooldown, the refusal is retried inline, or the cooldown outlives its
// key; seam=the backend over a loopback provider, with the counter the alert
// reads.
#[tokio::test]
async fn an_account_out_of_quota_is_asked_once_until_its_key_changes() {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use crate::backend::{BackendError, MemoryBackend as _};

    let (base_url, calls) = out_of_quota().await;
    let key = std::sync::Arc::new(ChangingKey(std::sync::Mutex::new("sk-first")));
    let backend = asking(base_url, &key);
    let (scope, turn) = settled_turn();
    let wait = Duration::from_secs(5);
    let metrics = af_observability::test_util::Capture::install();
    let records = af_core::test_util::trace::Capture::install();
    let refused = [
        ("operation", "embed_search"),
        ("http_status_class", "4xx"),
        ("provider_code", "insufficient_quota"),
    ];
    let family = "agentsfleet_memory_backend_degraded_total";
    let before = metrics.sum(family, &refused);

    // Each search falls back to Postgres, which this test leaves unreachable.
    for _ in 0..3 {
        let fell_back = backend.search(&scope, "staging region", 5, wait).await;
        assert!(matches!(
            fell_back,
            Err(BackendError::Datastore { refused: false, .. })
        ));
    }
    let events = records.events();
    let held: Vec<_> = events
        .iter()
        .filter(|event| event.field("event") == Some("memory_search_held"))
        .collect();
    assert_eq!(held.len(), 2, "each search the first refusal held");
    for event in held {
        assert_eq!(event.field("reason"), Some("out_of_quota"));
        assert!(event.field("wait_seconds").is_some());
    }
    let held = backend.ingest_turn(&scope, &turn, wait).await;
    assert!(matches!(held, Err(BackendError::CoolingDown { .. })));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(metrics.sum(family, &refused), before + 1);

    *key.0.lock().expect("fixture mutex is unpoisoned") = "sk-second";
    let asked = backend.ingest_turn(&scope, &turn, wait).await;
    assert!(asked.is_err_and(|failure| failure.http_status() == Some(429)));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
