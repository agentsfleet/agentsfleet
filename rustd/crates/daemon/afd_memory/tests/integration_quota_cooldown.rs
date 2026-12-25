//! A turn settled while the memory model cannot be used: it waits in the
//! queue, recall still answers from Postgres, and it is saved afterwards,
//! however long the outage was.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_observability::test_util::Capture as Metrics;
use af_secrets::Scrub;
use afd_db::test_util::mint_id;
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, HybridKeySource, KeyLookup,
    PgHybridBackend,
};
use afd_memory::backend::{MemoryBackend, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::integration_hybrid::INGEST_QUEUE_LOCK;
use crate::workspace::{Grants, Workspace, delta};

/// Failures in a row, past the few a retry would absorb.
const FAILURES: i32 = 8;
/// What the provider's model takes from a turn, and what it would make of it.
const LEARNED: &str = "Staging runs in eu-west.";
const OUTDATED: &str = "Staging runs in us-east.";

/// The account behind both the provider and the key that reads it.
#[derive(Debug, Default)]
struct Account {
    has_credit: AtomicBool,
    /// Whether its provider is down, whatever the credit.
    is_down: AtomicBool,
    /// Whether its model asks to change the first known fact instead of adding.
    rewrites: AtomicBool,
}

impl Account {
    /// The change its model asks for, on every turn alike.
    fn asks_for(&self) -> Value {
        if self.rewrites.load(Ordering::SeqCst) {
            return json!({"actions": [{"op": "UPDATE", "id": 0, "text": OUTDATED}]});
        }
        json!({"actions": [{"op": "ADD", "text": LEARNED}]})
    }
}

#[async_trait::async_trait]
impl HybridKeySource for Account {
    async fn api_key(&self) -> KeyLookup {
        let key = if self.has_credit.load(Ordering::SeqCst) {
            "sk-funded"
        } else {
            "sk-empty"
        };
        KeyLookup::Configured(SecretString::new(key.to_owned()))
    }
}

async fn answer(State(account): State<Arc<Account>>, Json(body): Json<Value>) -> Response {
    if account.is_down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if !account.has_credit.load(Ordering::SeqCst) {
        let refusal = json!({"error": {"code": "insufficient_quota"}});
        return (StatusCode::TOO_MANY_REQUESTS, Json(refusal)).into_response();
    }
    let Some(inputs) = body.get("input").and_then(Value::as_array) else {
        let actions = account.asks_for();
        let message = json!({"message": {"content": actions.to_string()}});
        return Json(json!({ "choices": [message] })).into_response();
    };
    let data: Vec<_> = (0..inputs.len())
        .map(|index| json!({"index": index, "embedding": vec![0.5_f32; 1536]}))
        .collect();
    Json(json!({ "data": data })).into_response()
}

#[expect(
    clippy::disallowed_methods,
    reason = "loopback test client reaches only the local provider"
)]
fn loopback_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("loopback client")
}

/// The provider's address, and a backend asking it under `account`'s key.
async fn backend(ws: &Workspace, account: &Arc<Account>) -> Arc<PgHybridBackend> {
    let app = Router::new()
        .route("/v1/embeddings", post(answer))
        .route("/v1/chat/completions", post(answer))
        .with_state(Arc::clone(account));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { drop(axum::serve(listener, app).await) });
    Arc::new(PgHybridBackend::new(
        ws.database.clone(),
        Entropy::new(),
        loopback_client(),
        HybridConfig {
            openai_base_url: format!("http://{address}/v1"),
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::clone(account) as Arc<dyn HybridKeySource>,
    ))
}

/// A queued turn's row.
#[derive(Debug, sqlx::FromRow)]
struct Job {
    saved: bool,
    abandoned: bool,
    attempt_count: i32,
    next_attempt_at: jiff_sqlx::Timestamp,
}

impl Job {
    /// Whether it still waits in the queue, having spent `attempts`.
    fn waits_after(&self, attempts: i32) -> bool {
        !self.saved && !self.abandoned && self.attempt_count == attempts
    }
}

async fn job(ws: &Workspace, turn: &Uuid7) -> Job {
    let mut connection = ws.database.acquire().await.expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *connection)
        .await
        .expect("begin");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("the memory role");
    sqlx::query_as(
        "SELECT completed_at IS NOT NULL AS saved, abandoned_at IS NOT NULL AS abandoned, \
                attempt_count, next_attempt_at \
         FROM memory.ingest_jobs WHERE turn_id = $1",
    )
    .bind(turn)
    .fetch_one(&mut *tx)
    .await
    .expect("the queued turn")
}

/// One settled turn queued at `now`, and the worker that drains the queue.
async fn queued(
    ws: &Workspace,
    fleet: &Uuid7,
    backend: &Arc<PgHybridBackend>,
    now: Timestamp,
) -> (Uuid7, IngestWorker) {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let asked = "Staging runs in eu-west.".to_owned();
    let turn = ScrubbedTurn::scrub(mint_id(), &scrub, asked, "Noted.".into(), false);
    let memories = Memories::new(ws.database.clone(), Entropy::new()).with_backend(
        Arc::clone(backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );
    memories
        .enqueue_turn(&ws.id, fleet, &turn, now)
        .await
        .expect("the turn queues");
    let worker = IngestWorker::new(
        ws.database.clone(),
        Arc::clone(backend) as Arc<dyn MemoryBackend>,
        memories.ingest_wake(),
    );
    (turn.turn_id().clone(), worker)
}

// Value: protects=nothing a fleet learned is lost while the memory account has
// no credit; fails_when=a refusal for quota spends a job's attempts and it is
// given up on, or recall stops answering; seam=the ingest worker over Postgres
// and a provider that refuses, then answers.
#[tokio::test(flavor = "multi_thread")]
async fn integration_a_turn_waits_out_an_empty_memory_account_and_is_then_saved() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("quota-owl", Grants::default()).await;
    let account = Arc::new(Account::default());
    let backend = backend(&ws, &account).await;
    let mut now = af_core::clock::now();
    let (turn, worker) = queued(&ws, &fleet, &backend, now).await;
    let (behind, _) = queued(&ws, &fleet, &backend, now).await;
    let untouched = job(&ws, &behind).await.next_attempt_at;
    let metrics = Metrics::install();
    let failed = [("backend", "pg_hybrid"), ("outcome", "unavailable")];
    let before = metrics.histogram_count("agentsfleet.memory.ingest_ms", &failed);

    for round in 0..FAILURES {
        assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
        assert!(job(&ws, &turn).await.waits_after(0));
        if round == 0 {
            let left = job(&ws, &behind).await.next_attempt_at;
            assert_eq!(left, untouched, "a held pass leaves the jobs behind alone");
        }
        now = af_core::clock::after(now, Duration::from_mins(6));
    }
    assert_eq!(
        metrics.histogram_count("agentsfleet.memory.ingest_ms", &failed),
        before + 1,
        "a call that was never sent is no failed save"
    );
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let known = delta(
        "deploy_window",
        "semantic",
        af_wire::memory::Visibility::Fleet,
    );
    ws.memories
        .capture(&fleet, &[known], now)
        .await
        .expect("a known fact");
    let recalled = backend
        .search(&scope, "deploy_window", 5, Duration::from_secs(2))
        .await
        .expect("recall answers from Postgres");
    assert!(
        recalled
            .iter()
            .any(|hit| hit.content.contains("deploy_window"))
    );

    account.has_credit.store(true, Ordering::SeqCst);
    assert_eq!(worker.process_once(now).await.expect("a drain"), 2);
    assert!(job(&ws, &turn).await.saved);
    assert!(job(&ws, &behind).await.saved);
    ws.cleanup().await;
}

// Value: protects=an outage longer than a few retries loses no turn;
// fails_when=a job is given up on for having failed too often; seam=the ingest
// worker over Postgres and a provider that is down, then answers.
#[tokio::test(flavor = "multi_thread")]
async fn integration_a_turn_outlasts_a_long_provider_outage() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("outage-otter", Grants::default()).await;
    let account = Arc::new(Account {
        has_credit: AtomicBool::new(true),
        is_down: AtomicBool::new(true),
        rewrites: AtomicBool::new(false),
    });
    let backend = backend(&ws, &account).await;
    let mut now = af_core::clock::now();
    let (turn, worker) = queued(&ws, &fleet, &backend, now).await;

    for failed in 1..=FAILURES {
        assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
        let waiting = job(&ws, &turn).await;
        assert!(waiting.waits_after(failed));
        let wait = af_core::clock::elapsed(now, waiting.next_attempt_at.to_jiff()).as_secs();
        let doubled = 1_u64 << failed;
        assert!(
            (doubled..doubled + 10).contains(&wait),
            "{failed}: {wait} s"
        );
        now = af_core::clock::after(now, Duration::from_hours(1));
    }

    account.is_down.store(false, Ordering::SeqCst);
    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
    let saved = job(&ws, &turn).await;
    assert!(saved.saved);
    assert_eq!(saved.attempt_count, FAILURES);
    ws.cleanup().await;
}

// Value: protects=a turn saved late does not undo what the fleet learned while
// it waited; fails_when=the old turn's change is written over a newer fact;
// seam=the ingest worker, the queue's own times and the fact in Postgres.
#[tokio::test(flavor = "multi_thread")]
async fn integration_a_turn_saved_late_does_not_overwrite_a_newer_fact() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("late-lark", Grants::default()).await;
    let account = Arc::new(Account {
        has_credit: AtomicBool::new(true),
        ..Account::default()
    });
    let backend = backend(&ws, &account).await;
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let now = af_core::clock::now();
    let hour_ago = af_core::clock::before(now, Duration::from_hours(1));
    let (late, worker) = queued(&ws, &fleet, &backend, hour_ago).await;
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let newer = ScrubbedTurn::scrub(mint_id(), &scrub, LEARNED.into(), String::new(), false);
    backend
        .ingest_turn(&scope, &newer, Duration::from_secs(5))
        .await
        .expect("the newer turn is saved first");

    account.rewrites.store(true, Ordering::SeqCst);
    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);

    assert!(job(&ws, &late).await.saved);
    let known = backend
        .search(&scope, "staging", 5, Duration::from_secs(2))
        .await
        .expect("recall");
    let known: Vec<_> = known.iter().map(|hit| hit.content.as_str()).collect();
    assert_eq!(known, [LEARNED]);
    ws.cleanup().await;
}
