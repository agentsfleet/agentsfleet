//! Edge-case integration coverage for Postgres hybrid memory and `IngestWorker`:
//! FTS reconcile fallback on embed failure, UPDATE/DELETE mutations, FK-deleted
//! fleets, `PgTextBackend` trait methods, purge degradation, and worker abandonment.
#![expect(
    clippy::expect_used,
    reason = "integration tests assert invariants by panicking"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_secrets::Scrub;
use afd_db::test_util::mint_id;
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, PgHybridBackend, StaticKeySource,
};
use afd_memory::backend::pg_text::PgTextBackend;
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories, PgStore};
use axum::routing::post;
use axum::{Json, Router, extract::State, http::StatusCode, response::IntoResponse};
use jiff::Timestamp;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::workspace::{Grants, Workspace};

const EMBEDDING_DIM: usize = 1536;
const START_AT: Timestamp = Timestamp::constant(1_765_000_000, 0);

#[derive(Default)]
struct EdgeStubState {
    embed_calls: AtomicUsize,
    chat_calls: AtomicUsize,
}

fn basis_vec(axis: usize) -> Vec<f32> {
    let mut v = vec![0.0_f32; EMBEDDING_DIM];
    if let Some(slot) = v.get_mut(axis % EMBEDDING_DIM) {
        *slot = 1.0;
    }
    v
}

async fn edge_embeddings(
    State(state): State<Arc<EdgeStubState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let call = state.embed_calls.fetch_add(1, Ordering::SeqCst);
    // Fail the 2nd embed call (non-retryable 400) so `search_related_facts_fts` runs.
    if call == 2 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "forced embed fallback"})),
        )
            .into_response();
    }
    let inputs: Vec<String> = match body.get("input") {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    };
    let data: Vec<Value> = inputs
        .iter()
        .enumerate()
        .map(|(i, _)| json!({"index": i, "embedding": basis_vec(i)}))
        .collect();
    (StatusCode::OK, Json(json!({"data": data}))).into_response()
}

async fn edge_chat(State(state): State<Arc<EdgeStubState>>) -> impl IntoResponse {
    let call = state.chat_calls.fetch_add(1, Ordering::SeqCst);
    let actions = match call {
        0 => json!({"actions": [
            {"op": "ADD", "text": "Primary cache uses Redis 7."},
            {"op": "ADD", "text": "Legacy queue is deprecated."}
        ]}),
        1 => json!({"actions": [
            {"op": "UPDATE", "id": 0, "text": "Primary cache uses Valkey 8."},
            {"op": "DELETE", "id": 1}
        ]}),
        2 => json!({"actions": []}),
        _ => json!({"actions": [{"op": "ADD", "text": "Ephemeral fleet fact."}]}),
    };
    (
        StatusCode::OK,
        Json(json!({"choices": [{"message": {"content": actions.to_string()}}]})),
    )
}

async fn start_edge_stub() -> (String, tokio::task::JoinHandle<()>) {
    let state = Arc::new(EdgeStubState::default());
    let app = Router::new()
        .route("/v1/embeddings", post(edge_embeddings))
        .route("/v1/chat/completions", post(edge_chat))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });
    (format!("http://{addr}/v1"), handle)
}

#[expect(
    clippy::disallowed_methods,
    reason = "loopback test HTTP client connects only to local mock OpenAI server"
)]
fn loopback_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("loopback client")
}

#[derive(Debug)]
struct FailingBackend;

#[async_trait::async_trait]
impl MemoryBackend for FailingBackend {
    fn name(&self) -> &'static str {
        "failing_test"
    }
    async fn search(
        &self,
        _: &MemoryScope,
        _: &str,
        _: usize,
        _: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        Err(BackendError::Unauthorized)
    }
    async fn ingest_turn(
        &self,
        _: &MemoryScope,
        _: &ScrubbedTurn,
        _: Duration,
    ) -> Result<(), BackendError> {
        Err(BackendError::BadResponse("an unreadable reply".to_owned()))
    }
    async fn purge_fleet(&self, _: &Uuid7, _: &Uuid7) -> Result<(), BackendError> {
        Err(BackendError::Timeout)
    }
    async fn purge_workspace(&self, _: &Uuid7) -> Result<(), BackendError> {
        Err(BackendError::Timeout)
    }
}

#[derive(Debug)]
struct MultiHitBackend {
    own: String,
    other: String,
}

#[async_trait::async_trait]
impl MemoryBackend for MultiHitBackend {
    fn name(&self) -> &'static str {
        "multi_hit_test"
    }
    async fn search(
        &self,
        _: &MemoryScope,
        _: &str,
        _: usize,
        _: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        Ok(vec![
            MemoryHit {
                id: "o1".into(),
                content: "dup".into(),
                score: 1.0,
                writer_fleet_id: Some(self.own.clone()),
                shared: false,
            },
            MemoryHit {
                id: "o2".into(),
                content: "dup".into(),
                score: 0.9,
                writer_fleet_id: Some(self.own.clone()),
                shared: false,
            },
            MemoryHit {
                id: "o3".into(),
                content: "own-second".into(),
                score: 0.8,
                writer_fleet_id: Some(self.own.clone()),
                shared: false,
            },
            MemoryHit {
                id: "s1".into(),
                content: "shared-one".into(),
                score: 0.7,
                writer_fleet_id: Some(self.other.clone()),
                shared: true,
            },
            MemoryHit {
                id: "s2".into(),
                content: "shared-two".into(),
                score: 0.6,
                writer_fleet_id: Some(self.other.clone()),
                shared: true,
            },
        ])
    }
    async fn ingest_turn(
        &self,
        _: &MemoryScope,
        _: &ScrubbedTurn,
        _: Duration,
    ) -> Result<(), BackendError> {
        Ok(())
    }
    async fn purge_fleet(&self, _: &Uuid7, _: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
    async fn purge_workspace(&self, _: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

async fn verify_fallback_and_multi_hit_recall(ws: &Workspace, fleet: &Uuid7) {
    let failing = Memories::new(ws.database.clone(), Entropy::new())
        .with_backend(Arc::new(FailingBackend), Duration::from_secs(1));
    let recalled = failing
        .recall(fleet, "Valkey", 1)
        .await
        .expect("degrades to pg");
    assert_ne!(recalled.memory.len(), 0);
    failing.purge_fleet(&ws.id, fleet).await;
    failing.purge_workspace(&ws.id).await;

    let multi = Memories::new(ws.database.clone(), Entropy::new()).with_backend(
        Arc::new(MultiHitBackend {
            own: fleet.as_str().to_owned(),
            other: mint_id().as_str().to_owned(),
        }),
        Duration::from_secs(1),
    );
    let capped = multi.recall(fleet, "dup", 1).await.expect("capped recall");
    assert_eq!(capped.memory.len(), 1);
    assert_eq!(capped.shared.len(), 1);
}

async fn verify_unreachable_worker_loop(ws: &Workspace, fleet: &Uuid7) {
    let dead_env = af_core::env::MapEnv::from_pairs([
        (
            afd_db::config::DbRole::Api.url_knob(),
            "postgres://127.0.0.1:1/none",
        ),
        (afd_db::config::ACQUIRE_TIMEOUT_KNOB, "50"),
    ]);
    let dead_pool = afd_db::config::PoolConfig::resolve(&dead_env, afd_db::config::DbRole::Api)
        .expect("lazy dead pool");
    let dead_db = afd_db::Db::unreachable(&dead_pool);
    let dead_hybrid = PgHybridBackend::new(
        dead_db.clone(),
        Entropy::new(),
        loopback_client(),
        HybridConfig {
            openai_base_url: "http://127.0.0.1:1/v1".into(),
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::new(StaticKeySource::none()),
    );
    let _err = dead_hybrid
        .search(
            &MemoryScope {
                workspace_id: ws.id.clone(),
                fleet_id: fleet.clone(),
                include_shared: false,
            },
            "query",
            5,
            Duration::from_millis(50),
        )
        .await
        .expect_err("unreachable db search fails");
    let wake = Arc::new(Notify::new());
    let dead_worker = IngestWorker::new(dead_db, Arc::new(FailingBackend), Arc::clone(&wake));
    let cancel = tokio_util::sync::CancellationToken::new();
    let handle = tokio::spawn(dead_worker.run(cancel.clone()));
    tokio::time::sleep(Duration::from_millis(100)).await;
    wake.notify_one();
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.cancel();
    handle.await.expect("worker stopped cleanly");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_hybrid_fts_fallback_update_delete_and_purge() {
    let _guard = crate::test_integration_hybrid::INGEST_QUEUE_LOCK
        .lock()
        .await;
    let (base_url, _stub) = start_edge_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-edges", Grants::default()).await;
    let backend = Arc::new(PgHybridBackend::new(
        ws.database.clone(),
        Entropy::new(),
        loopback_client(),
        HybridConfig {
            openai_base_url: base_url,
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::new(StaticKeySource::some(SecretString::new("sk-edge".into()))),
    ));
    assert_eq!(backend.name(), "pg_hybrid");

    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let turn1 = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Cache is Redis 7.".into(),
        "Legacy queue deprecated.".into(),
        true,
    );
    backend
        .ingest_turn(&scope, &turn1, Duration::from_secs(5))
        .await
        .expect("turn1");

    let turn2 = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Moved cache to Valkey 8.".into(),
        "Removed legacy queue.".into(),
        true,
    );
    backend
        .ingest_turn(&scope, &turn2, Duration::from_secs(5))
        .await
        .expect("turn2");

    let noop_turn = ScrubbedTurn::scrub(mint_id(), &scrub, "no facts".into(), "ok".into(), false);
    backend
        .ingest_turn(&scope, &noop_turn, Duration::from_secs(5))
        .await
        .expect("empty actions ok");
    let missing_scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: mint_id(),
        include_shared: false,
    };
    let empty_turn = ScrubbedTurn::scrub(mint_id(), &scrub, String::new(), String::new(), false);
    backend
        .ingest_turn(&missing_scope, &empty_turn, Duration::from_secs(5))
        .await
        .expect("fk drop ok");

    let healthy = Memories::new(ws.database.clone(), Entropy::new()).with_backend(
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );
    healthy.purge_fleet(&ws.id, &fleet).await;
    healthy.purge_workspace(&ws.id).await;
    backend
        .purge_fleet(&ws.id, &fleet)
        .await
        .expect("hybrid purge fleet");
    backend
        .purge_workspace(&ws.id)
        .await
        .expect("hybrid purge ws");

    let text_backend = PgTextBackend::new(PgStore::new(ws.database.clone(), Entropy::new()));
    assert_eq!(text_backend.name(), "pg_text");
    text_backend
        .ingest_turn(&scope, &turn1, Duration::from_secs(1))
        .await
        .expect("pg_text ingest");
    text_backend
        .purge_fleet(&ws.id, &fleet)
        .await
        .expect("pg_text purge fleet");
    text_backend
        .purge_workspace(&ws.id)
        .await
        .expect("pg_text purge ws");

    verify_fallback_and_multi_hit_recall(&ws, &fleet).await;
    ws.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_ingest_worker_abandons_corrupt_and_non_retryable_jobs() {
    let _guard = crate::test_integration_hybrid::INGEST_QUEUE_LOCK
        .lock()
        .await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-abandon", Grants::default()).await;
    let memories = Memories::new(ws.database.clone(), Entropy::new());
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let turn = ScrubbedTurn::scrub(mint_id(), &scrub, "u".into(), "a".into(), false);
    assert!(
        memories
            .enqueue_turn(&ws.id, &fleet, &turn, START_AT)
            .await
            .expect("enqueue")
    );
    assert!(
        !memories
            .enqueue_turn(&ws.id, &fleet, &turn, START_AT)
            .await
            .expect("dedupe enqueue")
    );

    let corrupt_id = mint_id();
    let mut conn = ws.database.acquire().await.expect("conn");
    let mut tx = sqlx::Connection::begin(&mut *conn).await.expect("tx");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("role");
    sqlx::query(
        "INSERT INTO memory.ingest_jobs (id, workspace_id, fleet_id, turn_id, payload_json, attempt_count, next_attempt_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, '{corrupt', 0, $5, $5, $5)",
    )
    .bind(&corrupt_id)
    .bind(&ws.id)
    .bind(&fleet)
    .bind(mint_id())
    .bind(jiff_sqlx::ToSqlx::to_sqlx(START_AT))
    .execute(&mut *tx)
    .await
    .expect("insert corrupt");
    tx.commit().await.expect("commit");

    let worker = IngestWorker::new(
        ws.database.clone(),
        Arc::new(FailingBackend),
        Arc::new(Notify::new()),
    );
    let metrics = af_observability::test_util::Capture::install();
    let failed_at = || metrics.gauge("agentsfleet_memory_last_failed_save_seconds", &[]);
    let before = failed_at();
    assert!(worker.process_once(START_AT).await.expect("process_once") >= 2);
    // A turn given up for its own reply is not the newest failed save.
    assert_eq!(failed_at(), before);
    let mut read_tx = sqlx::Connection::begin(&mut *conn).await.expect("read tx");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *read_tx)
        .await
        .expect("read role");
    let abandoned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM memory.ingest_jobs WHERE fleet_id = $1 AND abandoned_at IS NOT NULL",
    )
    .bind(&fleet)
    .fetch_one(&mut *read_tx)
    .await
    .expect("abandoned count");
    read_tx.commit().await.expect("commit read");
    assert_eq!(abandoned, 2);

    memories.purge_workspace(&ws.id).await;
    verify_unreachable_worker_loop(&ws, &fleet).await;
    ws.cleanup().await;
}
