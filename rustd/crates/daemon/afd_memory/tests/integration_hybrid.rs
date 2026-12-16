//! Live Postgres 19 `pgvector` + `GIN` hybrid semantic & compounding memory tests (`M269_001`).
//!
//! Exercises the real [`PgHybridBackend`] + [`IngestWorker`] against live Postgres
//! `memory.entries` (`HNSW` cosine + `GIN` `tsvector` Reciprocal Rank Fusion) with a
//! tiny deterministic in-process OpenAI-compatible HTTP stub.
#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "integration suite drives loopback HTTP stub and fails loudly on broken preconditions"
)]

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_secrets::Scrub;
use af_wire::memory::Visibility;
use afd_db::test_util::mint_id;
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, HybridKeySource, KeyLookup,
    PgHybridBackend, StaticKeySource,
};
use afd_memory::backend::{MemoryBackend, MemoryScope, ScrubbedTurn};
use afd_memory::window::{IDENTITY_CATEGORY, RULES_CATEGORY};
use afd_memory::{IngestWorker, Memories};
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::workspace::{Grants, Workspace, delta};

const START_AT: jiff::Timestamp = jiff::Timestamp::constant(1_760_100_000, 0);
const DIM: usize = 1536;

/// Serializes tests draining the shared `memory.ingest_jobs` table.
pub(crate) static INGEST_QUEUE_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Clone, Default)]
struct StubState {
    seen_chat_prompts: Arc<Mutex<Vec<String>>>,
    fail_embeddings: Arc<std::sync::atomic::AtomicBool>,
    embed_calls: Arc<std::sync::atomic::AtomicUsize>,
}

/// Deterministic 1536-dim embedding mapping synonymous engineering concepts to shared axes.
fn concept_embedding(text: &str) -> Vec<f32> {
    let lower = text.to_ascii_lowercase();
    let mut vec = vec![0.0_f32; DIM];
    let buckets: &[&[&str]] = &[
        &["rollback", "revert", "reverted", "checkout", "release"],
        &["staging", "eu-west", "us-east", "deploy", "region"],
        &["database", "postgres", "pgvector", "migration", "schema"],
        &["secret", "stripe", "token", "rotated", "credential"],
    ];
    for (axis, words) in buckets.iter().enumerate() {
        for word in *words {
            if lower.contains(word)
                && let Some(slot) = vec.get_mut(axis)
            {
                *slot += 1.0;
            }
        }
    }
    for token in lower.split(|c: char| !c.is_alphanumeric()) {
        if token.len() < 3 {
            continue;
        }
        let hash = token.bytes().fold(5381_usize, |acc, b| {
            acc.wrapping_mul(33).wrapping_add(usize::from(b))
        });
        if let Some(slot) = vec.get_mut(16 + (hash % (DIM - 16))) {
            *slot += 0.25;
        }
    }
    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    } else if let Some(first) = vec.first_mut() {
        *first = 1.0;
    }
    vec
}

async fn handle_embeddings(
    State(state): State<StubState>,
    axum::Json(body): axum::Json<Value>,
) -> (StatusCode, axum::Json<Value>) {
    state
        .embed_calls
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if state
        .fail_embeddings
        .load(std::sync::atomic::Ordering::Relaxed)
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(json!({ "error": "down" })),
        );
    }
    let inputs: Vec<String> = match body.get("input") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(ToOwned::to_owned)
            .collect(),
        Some(Value::String(single)) => vec![single.clone()],
        _ => Vec::new(),
    };
    let data: Vec<Value> = inputs
        .iter()
        .enumerate()
        .map(|(index, text)| json!({ "index": index, "embedding": concept_embedding(text) }))
        .collect();
    (StatusCode::OK, axum::Json(json!({ "data": data })))
}

async fn handle_chat(
    State(state): State<StubState>,
    axum::Json(body): axum::Json<Value>,
) -> axum::Json<Value> {
    let prompt = body
        .pointer("/messages/1/content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    state.seen_chat_prompts.lock().await.push(prompt.clone());
    let (existing, new_turn) = prompt
        .split_once("\nNew turn:\n")
        .unwrap_or(("", prompt.as_str()));
    let content = if new_turn.contains("staging moved to us-east")
        && existing.contains("0: Staging")
    {
        json!({ "actions": [{ "op": "UPDATE", "id": 0, "text": "Staging runs in us-east." }] })
    } else if new_turn.contains("decommissioned staging") && existing.contains("0: Staging") {
        json!({ "actions": [{ "op": "DELETE", "id": 0 }] })
    } else if new_turn.contains("reverted release v1.4") {
        json!({ "actions": [{ "op": "ADD", "text": "Last Friday we reverted release v1.4 after elevated checkout errors." }] })
    } else if new_turn.contains("UZ-MCP-004") {
        json!({ "actions": [{ "op": "ADD", "text": "Ticket OPS-99 tracks error code UZ-MCP-004 on staging." }] })
    } else if new_turn.contains("Staging runs in eu-west") {
        json!({ "actions": [{ "op": "ADD", "text": "Staging runs in eu-west." }] })
    } else if new_turn.contains("Rotated") {
        let line = new_turn
            .lines()
            .find(|l| l.starts_with("Assistant: "))
            .unwrap_or("Assistant: Rotated credential.")
            .trim_start_matches("Assistant: ");
        json!({ "actions": [{ "op": "ADD", "text": line }] })
    } else {
        json!({ "actions": [] })
    };
    axum::Json(json!({
        "choices": [{ "message": { "content": content.to_string() } }]
    }))
}

async fn start_stub() -> (String, StubState, tokio::task::JoinHandle<()>) {
    let state = StubState::default();
    let app = Router::new()
        .route("/v1/embeddings", post(handle_embeddings))
        .route("/v1/chat/completions", post(handle_chat))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind stub");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });
    (format!("http://{addr}/v1"), state, handle)
}

fn hybrid_backend(workspace: &Workspace, base_url: String) -> Arc<PgHybridBackend> {
    let cfg = HybridConfig {
        openai_base_url: base_url,
        llm_model: DEFAULT_LLM_MODEL.to_owned(),
        embed_model: DEFAULT_EMBED_MODEL.to_owned(),
    };
    Arc::new(PgHybridBackend::new(
        workspace.database.clone(),
        Entropy::new(),
        reqwest::Client::new(),
        cfg,
        Arc::new(StaticKeySource::some(SecretString::new(
            "test-key".to_owned(),
        ))),
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_hybrid_rrf_semantic_and_exact_gin_recall() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let (base_url, state, _handle) = start_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-alpha", Grants::default()).await;
    let backend = hybrid_backend(&ws, base_url);
    let memories = Memories::new(ws.database.clone(), Entropy::new()).with_backend(
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");

    let turn_a = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Remember that last Friday we reverted release v1.4 after elevated checkout errors.".into(),
        "Noted the v1.4 revert.".into(),
        false,
    );
    let turn_b = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Track UZ-MCP-004 under OPS-99.".into(),
        "Recorded ticket OPS-99 for UZ-MCP-004.".into(),
        false,
    );
    memories
        .enqueue_turn(&ws.id, &fleet, &turn_a, START_AT)
        .await
        .expect("enqueue A");
    memories
        .enqueue_turn(&ws.id, &fleet, &turn_b, START_AT)
        .await
        .expect("enqueue B");

    let worker = IngestWorker::new(
        ws.database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        memories.ingest_wake(),
    );
    assert!(worker.process_once(START_AT).await.expect("drain") >= 2);

    // Run-start `load()` reads directly from Postgres `memory.entries` with ZERO OpenAI calls.
    let embeds_before_load = state.embed_calls.load(std::sync::atomic::Ordering::Relaxed);
    let loaded = memories.load(&fleet).await.expect("run-start load");
    assert_eq!(
        state.embed_calls.load(std::sync::atomic::Ordering::Relaxed),
        embeds_before_load,
        "run-start load() must not call external /embeddings"
    );
    assert!(
        loaded
            .memory
            .iter()
            .any(|m| m.content.contains("reverted release v1.4")),
        "compounded semantic facts load natively from Postgres memory.entries"
    );

    // Semantic query with zero keyword overlap invokes PgHybridBackend::search() via MemoryBackend.
    let semantic = memories
        .recall(&fleet, "rollback procedure", 5)
        .await
        .expect("semantic recall");
    assert_eq!(
        state.embed_calls.load(std::sync::atomic::Ordering::Relaxed),
        embeds_before_load + 1,
        "memory_recall must invoke PgHybridBackend::search() once for the query embedding"
    );
    assert!(
        semantic
            .memory
            .iter()
            .any(|m| m.content.contains("reverted release v1.4")),
        "expected semantic hit, got: {:?}",
        semantic.memory
    );

    // Exact code query recalls the ticket fact via GIN tsvector.
    let exact = memories
        .recall(&fleet, "UZ-MCP-004", 5)
        .await
        .expect("exact recall");
    assert!(
        exact.memory.iter().any(|m| m.content.contains("OPS-99")),
        "expected GIN exact hit, got: {:?}",
        exact.memory
    );

    // Degraded embeddings fall back cleanly to Postgres GIN full-text search without failing.
    state
        .fail_embeddings
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let fallback = memories
        .recall(&fleet, "OPS-99", 5)
        .await
        .expect("degraded fallback recall");
    assert!(
        fallback
            .memory
            .iter()
            .any(|m| m.content.contains("UZ-MCP-004"))
    );
    ws.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_hybrid_reconciles_add_update_delete_and_scrubs_secrets() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let (base_url, state, _handle) = start_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-reconcile", Grants::default()).await;
    let backend = hybrid_backend(&ws, base_url);
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };

    let raw_secret = "sk-live-super-secret-999111";
    let scrub = Scrub::of([("stripe_key".to_owned(), raw_secret)]).expect("scrub");

    // 1. ADD Staging runs in eu-west.
    let t1 = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Staging runs in eu-west.".into(),
        "Saved.".into(),
        false,
    );
    backend
        .ingest_turn(&scope, &t1, Duration::from_secs(5))
        .await
        .expect("add");
    let hits = backend
        .search(&scope, "staging region", 5, Duration::from_secs(2))
        .await
        .expect("search 1");
    assert!(hits.iter().any(|h| h.content == "Staging runs in eu-west."));

    // 2. UPDATE supersedes eu-west -> us-east in place.
    let t2 = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "staging moved to us-east".into(),
        "Updated.".into(),
        false,
    );
    backend
        .ingest_turn(&scope, &t2, Duration::from_secs(5))
        .await
        .expect("update");
    let hits2 = backend
        .search(&scope, "staging region", 5, Duration::from_secs(2))
        .await
        .expect("search 2");
    assert!(
        hits2
            .iter()
            .any(|h| h.content == "Staging runs in us-east.")
    );
    assert!(
        !hits2
            .iter()
            .any(|h| h.content == "Staging runs in eu-west.")
    );

    // 3. DELETE removes invalidated fact.
    let t3 = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "We decommissioned staging.".into(),
        "Removed.".into(),
        false,
    );
    backend
        .ingest_turn(&scope, &t3, Duration::from_secs(5))
        .await
        .expect("delete");
    let hits3 = backend
        .search(&scope, "staging region", 5, Duration::from_secs(2))
        .await
        .expect("search 3");
    assert!(!hits3.iter().any(|h| h.content.contains("Staging runs in")));

    // 4. Secret scrubbing ensures raw secret never leaves Postgres.
    let t4 = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        format!("Rotate {raw_secret}"),
        format!("Rotated {raw_secret} safely."),
        false,
    );
    backend
        .ingest_turn(&scope, &t4, Duration::from_secs(5))
        .await
        .expect("secret turn");
    let prompts = state.seen_chat_prompts.lock().await;
    assert!(prompts.iter().all(|p| !p.contains(raw_secret)));
    assert!(prompts.iter().any(|p| p.contains("«secret:stripe_key»")));
    drop(prompts);
    ws.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_hybrid_enforces_tenant_isolation_and_pinned_priority() {
    let (base_url, _state, _handle) = start_stub().await;
    let ws_a = Workspace::create().await;
    let ws_b = Workspace::create().await;
    let fleet_a = ws_a
        .fleet(
            "tenant-a",
            Grants {
                read: false,
                publish: true,
            },
        )
        .await;
    let fleet_b = ws_b
        .fleet(
            "tenant-b",
            Grants {
                read: true,
                publish: false,
            },
        )
        .await;
    let backend = hybrid_backend(&ws_a, base_url);
    let memories_a = Memories::new(ws_a.database.clone(), Entropy::new()).with_backend(
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );
    let memories_b = Memories::new(ws_b.database.clone(), Entropy::new()).with_backend(
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );

    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let shared_turn = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Staging runs in eu-west.".into(),
        "Noted.".into(),
        true,
    );
    let scope_a = MemoryScope {
        workspace_id: ws_a.id.clone(),
        fleet_id: fleet_a.clone(),
        include_shared: false,
    };
    backend
        .ingest_turn(&scope_a, &shared_turn, Duration::from_secs(5))
        .await
        .expect("ingest A");

    // Workspace B never sees Workspace A's workspace-shared fact.
    let cross = memories_b
        .recall(&fleet_b, "staging region", 5)
        .await
        .expect("recall B");
    assert_eq!(cross.memory.len(), 0);
    assert_eq!(cross.shared.len(), 0);

    // Pinned identity + rules entries stay ahead in load window.
    let pinned = [
        delta("id", IDENTITY_CATEGORY, Visibility::Fleet),
        delta("rule", RULES_CATEGORY, Visibility::Fleet),
    ];
    memories_a
        .capture(&fleet_a, &pinned, START_AT)
        .await
        .expect("capture pinned");
    let loaded = memories_a.load(&fleet_a).await.expect("load A");
    assert!(
        loaded
            .memory
            .iter()
            .any(|m| m.category == IDENTITY_CATEGORY)
    );
    assert!(loaded.memory.iter().any(|m| m.category == RULES_CATEGORY));
    ws_a.cleanup().await;
    ws_b.cleanup().await;
}

async fn seed_unrelated_fillers(ws: &Workspace, fleet: &af_core::id::Uuid7, count: u32) {
    let filler_vec = format!(
        "[{}]",
        concept_embedding("unrelated filler note")
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut conn = ws.database.acquire().await.expect("db conn");
    let mut tx = sqlx::Connection::begin(&mut *conn).await.expect("begin tx");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("memory role");
    for idx in 0..count {
        let content = format!("Unrelated operational filler fact #{idx} about printers.");
        let later = jiff_sqlx::ToSqlx::to_sqlx(af_core::clock::after(
            af_core::clock::now(),
            Duration::from_secs(u64::from(idx) + 10),
        ));
        sqlx::query(
            "INSERT INTO memory.entries (id, fleet_id, workspace_id, key, content, category, workspace_visible, embedding, content_hash, tsv, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, 'semantic', false, $6::text::public.vector, $7, to_tsvector('simple', $5), $8, $8)",
        )
        .bind(mint_id())
        .bind(fleet)
        .bind(&ws.id)
        .bind(format!("fact:filler-{idx}"))
        .bind(&content)
        .bind(&filler_vec)
        .bind(format!("hash-{idx}"))
        .bind(later)
        .execute(&mut *tx)
        .await
        .expect("insert filler");
    }
    tx.commit().await.expect("commit fillers");
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_hybrid_reconciles_old_fact_past_newest_thirty() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let (base_url, _state, _handle) = start_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-old-fact", Grants::default()).await;
    let backend = hybrid_backend(&ws, base_url);
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");

    let old_turn = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Staging runs in eu-west.".into(),
        "Noted.".into(),
        false,
    );
    backend
        .ingest_turn(&scope, &old_turn, Duration::from_secs(5))
        .await
        .expect("ingest old staging fact");
    seed_unrelated_fillers(&ws, &fleet, 35).await;

    let correction = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "staging moved to us-east".into(),
        "Updated staging.".into(),
        false,
    );
    backend
        .ingest_turn(&scope, &correction, Duration::from_secs(5))
        .await
        .expect("update old fact");
    let hits = backend
        .search(&scope, "staging region", 10, Duration::from_secs(2))
        .await
        .expect("search updated");
    assert!(hits.iter().any(|h| h.content == "Staging runs in us-east."));
    assert!(!hits.iter().any(|h| h.content == "Staging runs in eu-west."));
    ws.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_hybrid_supports_zero_key_local_fts() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let (base_url, _state, _handle) = start_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-zero-key-fts", Grants::default()).await;
    let zero_key_backend = Arc::new(PgHybridBackend::new(
        ws.database.clone(),
        Entropy::new(),
        reqwest::Client::new(),
        HybridConfig {
            openai_base_url: base_url,
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::new(StaticKeySource::none()),
    ));
    assert!(!zero_key_backend.can_ingest().await);
    let memories_zero = Memories::new(ws.database.clone(), Entropy::new()).with_backend(
        Arc::clone(&zero_key_backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );
    memories_zero
        .capture(
            &fleet,
            &[af_wire::memory::MemoryDelta {
                key: "deploy-note".into(),
                content: "Staging runs in the eu-west region for smoke checks.".into(),
                category: "note".into(),
                visibility: Visibility::Fleet,
            }],
            START_AT,
        )
        .await
        .expect("capture note");
    let local_fts = memories_zero
        .recall(&fleet, "staging region", 5)
        .await
        .expect("zero-key local GIN recall");
    assert!(
        local_fts
            .memory
            .iter()
            .any(|m| m.content.contains("eu-west region")),
        "expected zero-key GIN FTS hit for non-contiguous words, got: {:?}",
        local_fts.memory
    );
    ws.cleanup().await;
}

#[derive(Debug)]
struct SwitchableKeySource {
    state: Mutex<Option<Result<String, String>>>,
}

#[async_trait::async_trait]
impl HybridKeySource for SwitchableKeySource {
    async fn api_key(&self) -> KeyLookup {
        match self.state.lock().await.as_ref() {
            Some(Ok(key)) => KeyLookup::Configured(SecretString::new(key.clone())),
            Some(Err(reason)) => KeyLookup::Failed(reason.clone()),
            None => KeyLookup::Unconfigured,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_hybrid_retries_queued_job_after_key_failure_and_restores_facts() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let (base_url, _state, _handle) = start_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-key-retry", Grants::default()).await;
    let key_source = Arc::new(SwitchableKeySource {
        state: Mutex::new(Some(Err("temporary vault outage".to_owned()))),
    });
    let backend = Arc::new(PgHybridBackend::new(
        ws.database.clone(),
        Entropy::new(),
        reqwest::Client::new(),
        HybridConfig {
            openai_base_url: base_url,
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::clone(&key_source) as Arc<dyn HybridKeySource>,
    ));
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let turn = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Staging runs in eu-west.".into(),
        "Noted.".into(),
        false,
    );

    assert_eq!(
        backend
            .search(&scope, "   ", 5, Duration::from_secs(5))
            .await
            .expect("empty query returns empty")
            .len(),
        0
    );
    assert_eq!(
        backend
            .search(&scope, "eu-west", 0, Duration::from_secs(5))
            .await
            .expect("zero limit returns empty")
            .len(),
        0
    );
    let degraded_hits = backend
        .search(&scope, "eu-west", 5, Duration::from_secs(5))
        .await
        .expect("search degrades to FTS on transient key failure");
    assert_eq!(degraded_hits.len(), 0);

    assert!(
        backend
            .ingest_turn(&scope, &turn, Duration::from_secs(5))
            .await
            .expect_err("transient vault failure must fail retryably")
            .is_retryable()
    );
    assert!(backend.can_ingest().await);

    *key_source.state.lock().await = None;
    assert!(
        backend
            .ingest_turn(&scope, &turn, Duration::from_secs(5))
            .await
            .expect_err("absent key on already-queued job must retry")
            .is_retryable()
    );
    assert!(!backend.can_ingest().await);

    let memories = Memories::new(ws.database.clone(), Entropy::new()).with_backend(
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );
    *key_source.state.lock().await = Some(Err("vault pool busy".to_owned()));
    memories
        .enqueue_turn(&ws.id, &fleet, &turn, START_AT)
        .await
        .expect("enqueue job");
    let worker = IngestWorker::new(
        ws.database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        memories.ingest_wake(),
    );
    assert!(worker.process_once(START_AT).await.expect("first drain") >= 1);

    let (completed_after_fail, abandoned_after_fail, attempts) =
        read_ingest_job_state(&ws, &fleet, turn.turn_id()).await;
    assert!(completed_after_fail.is_none());
    assert!(abandoned_after_fail.is_none());
    assert_eq!(attempts, 1);

    let retry_at = af_core::clock::after(START_AT, Duration::from_secs(300));
    *key_source.state.lock().await = Some(Ok("test-openai-key".to_owned()));
    assert!(worker.process_once(retry_at).await.expect("second drain") >= 1);
    let (completed_after_ok, _, _) = read_ingest_job_state(&ws, &fleet, turn.turn_id()).await;
    assert!(completed_after_ok.is_some());
    let hits = backend
        .search(&scope, "staging region", 5, Duration::from_secs(2))
        .await
        .expect("search recovered fact");
    assert!(hits.iter().any(|h| h.content == "Staging runs in eu-west."));
    ws.cleanup().await;
}

async fn read_ingest_job_state(
    ws: &Workspace,
    fleet: &af_core::id::Uuid7,
    turn_id: &af_core::id::Uuid7,
) -> (
    Option<jiff_sqlx::Timestamp>,
    Option<jiff_sqlx::Timestamp>,
    i32,
) {
    let mut conn = ws.database.acquire().await.expect("db conn");
    let mut tx = sqlx::Connection::begin(&mut *conn).await.expect("begin tx");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("memory role");
    let row = sqlx::query_as(
        "SELECT completed_at, abandoned_at, attempt_count FROM memory.ingest_jobs WHERE fleet_id = $1 AND turn_id = $2",
    )
    .bind(fleet)
    .bind(turn_id)
    .fetch_one(&mut *tx)
    .await
    .expect("read job");
    tx.commit().await.expect("commit");
    row
}
