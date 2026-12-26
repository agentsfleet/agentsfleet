//! A memory model's provider and its account, answering on loopback, and the
//! queue a settled turn waits in.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_secrets::Scrub;
use afd_db::test_util::mint_id;
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, HybridKeySource, KeyLookup,
    PgHybridBackend,
};
use afd_memory::backend::{MemoryBackend, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::workspace::Workspace;

/// What the provider's model takes from a turn, and what it would make of it.
pub(crate) const LEARNED: &str = "Staging runs in eu-west.";
pub(crate) const OUTDATED: &str = "Staging runs in us-east.";

/// The account behind both the provider and the key that reads it.
#[derive(Debug, Default)]
pub(crate) struct Account {
    pub(crate) has_credit: AtomicBool,
    /// The calls it refused for having no credit.
    pub(crate) refused: AtomicUsize,
    /// The calls it was sent, answered or not.
    pub(crate) calls: AtomicUsize,
    /// Whether its provider is down, whatever the credit.
    pub(crate) is_down: AtomicBool,
    /// The one change its model asks for; none adds [`LEARNED`].
    pub(crate) asks: Mutex<Option<Value>>,
    /// The fleet whose facts a newer turn writes while the model answers.
    pub(crate) newer: tokio::sync::Mutex<Option<(afd_db::Db, Uuid7)>>,
    /// The entry a person forgets while the model answers, once: its fleet,
    /// named with its workspace, and its key.
    pub(crate) forgets: tokio::sync::Mutex<Option<(Memories, [Uuid7; 2], &'static str)>>,
    /// How many numbers its embedding model answers for a text; none is right.
    pub(crate) vector: Mutex<Option<usize>>,
}

impl Account {
    /// An account in credit whose provider answers.
    pub(crate) fn funded() -> Arc<Self> {
        Arc::new(Self {
            has_credit: AtomicBool::new(true),
            ..Self::default()
        })
    }

    /// The changes its model asks for: on every turn alike, except one that is
    /// told [`LEARNED`] was forgotten, of which it keeps nothing.
    fn asks_for(&self, prompt: &str) -> Value {
        if prompt.contains(&format!("<forgotten>\n- {LEARNED}\n</forgotten>")) {
            let held = prompt.contains(&format!("0: {LEARNED}\n"));
            let delete = json!({"op": "DELETE", "id": 0});
            return json!({ "actions": held.then_some(delete).as_slice() });
        }
        let asked = self.asks.lock().expect("fixture mutex is unpoisoned");
        let change = asked.clone();
        json!({ "actions": [change.unwrap_or_else(|| json!({"op": "ADD", "text": LEARNED}))] })
    }
}

/// Dates every fact of `fleet` at `at`, as a turn settled then would.
pub(crate) async fn date_facts(database: &afd_db::Db, fleet: &Uuid7, at: Timestamp) {
    let mut connection = database.acquire().await.expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *connection)
        .await
        .expect("begin");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("the memory role");
    sqlx::query("UPDATE memory.entries SET updated_at = $2 WHERE fleet_id = $1")
        .bind(fleet)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(at))
        .execute(&mut *tx)
        .await
        .expect("the facts take the date");
    tx.commit().await.expect("commit");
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
    account.calls.fetch_add(1, Ordering::SeqCst);
    if account.is_down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if !account.has_credit.load(Ordering::SeqCst) {
        account.refused.fetch_add(1, Ordering::SeqCst);
        let refusal = json!({"error": {"code": "insufficient_quota"}});
        return (StatusCode::TOO_MANY_REQUESTS, Json(refusal)).into_response();
    }
    let Some(inputs) = body.get("input").and_then(Value::as_array) else {
        if let Some((database, fleet)) = account.newer.lock().await.as_ref() {
            date_facts(database, fleet, af_core::clock::now()).await;
        }
        let forgets = account.forgets.lock().await.take();
        if let Some((memories, [workspace, fleet], key)) = forgets {
            let forgotten = memories.forget(&workspace, &fleet, key).await;
            forgotten.expect("the entry is forgotten");
        }
        let prompt = body.pointer("/messages/1/content").and_then(Value::as_str);
        let actions = account.asks_for(prompt.unwrap_or_default());
        let message = json!({"message": {"content": actions.to_string()}});
        return Json(json!({ "choices": [message] })).into_response();
    };
    let length = *account.vector.lock().expect("fixture mutex is unpoisoned");
    let vector = vec![0.5_f32; length.unwrap_or(1536)];
    let data: Vec<_> = (0..inputs.len())
        .map(|index| json!({"index": index, "embedding": vector}))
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
pub(crate) async fn backend(ws: &Workspace, account: &Arc<Account>) -> Arc<PgHybridBackend> {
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
pub(crate) struct Job {
    pub(crate) saved: bool,
    abandoned: bool,
    pub(crate) attempt_count: i32,
    pub(crate) next_attempt_at: jiff_sqlx::Timestamp,
}

impl Job {
    /// Whether it still waits in the queue, having spent `attempts`.
    pub(crate) fn waits_after(&self, attempts: i32) -> bool {
        !self.saved && !self.abandoned && self.attempt_count == attempts
    }
}

pub(crate) async fn job(ws: &Workspace, turn: &Uuid7) -> Job {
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
pub(crate) async fn queued(
    ws: &Workspace,
    fleet: &Uuid7,
    backend: &Arc<PgHybridBackend>,
    now: Timestamp,
) -> (Uuid7, IngestWorker) {
    queued_as(ws, fleet, backend, (now, false)).await
}

/// The same, the turn's facts shared with the workspace when `shared`.
pub(crate) async fn queued_as(
    ws: &Workspace,
    fleet: &Uuid7,
    backend: &Arc<PgHybridBackend>,
    (now, shared): (Timestamp, bool),
) -> (Uuid7, IngestWorker) {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let asked = "Staging runs in eu-west.".to_owned();
    let turn = ScrubbedTurn::scrub(mint_id(), &scrub, asked, "Noted.".into(), shared);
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
