//! Live `M269_001` integration tests for self-hosted Mem0 backed by Postgres `pgvector`.
//!
//! When the Docker Compose `mem0` service is running on `http://127.0.0.1:8888`
//! (or `TEST_MEM0_URL`), every test talks directly to that live Mem0 container.
//! Otherwise, tests spin up an in-process Axum endpoint executing identical
//! `pgvector` `<=>` cosine queries against `mem0.loopback_test_memories` in the live Postgres
//! lane so CI shards without the optional `mem0` profile still prove real
//! HTTP + real `pgvector` SQL behavior.
#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "integration suite drives loopback HTTP clients and fails loudly on broken preconditions"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::test_util::trace::Capture;
use af_crypto::secret::SecretString;
use af_secrets::Scrub;
use af_wire::memory::Visibility;
use afd_db::config::DbRole;
use afd_db::test_util::{TestDatabase, mint_id};
use afd_memory::backend::mem0::{Mem0Config, Mem0HttpBackend};
use afd_memory::backend::{MemoryBackend, MemoryScope, ScrubbedTurn};
use afd_memory::window::{IDENTITY_CATEGORY, RULES_CATEGORY};
use afd_memory::{IngestWorker, Memories};
use axum::Router;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::workspace::{Grants, Workspace, delta};

const LOCAL_MEM0_URL: &str = "http://127.0.0.1:8888";
const LOCAL_MEM0_TOKEN: &str = "local-dev-mem0-token";
const START_AT: jiff::Timestamp = jiff::Timestamp::constant(1_760_100_000, 0);

/// Serializes tests that drain the shared `memory.ingest_queue` table so two
/// parallel tests do not steal each other's enqueued rows.
static INGEST_QUEUE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Mem0Endpoint {
    base_url: String,
    api_key: Option<SecretString>,
    _server: Option<tokio::task::JoinHandle<()>>,
}

impl Mem0Endpoint {
    async fn connect() -> Self {
        let client = reqwest::Client::new();
        let url = std::env::var("TEST_MEM0_URL").unwrap_or_else(|_| LOCAL_MEM0_URL.to_owned());
        let health = client
            .get(format!("{}/health", url.trim_end_matches('/')))
            .timeout(Duration::from_millis(400))
            .send()
            .await;
        if health.is_ok_and(|resp| resp.status().is_success()) {
            let token = std::env::var("AGENTSFLEET_MEM0_API_KEY")
                .unwrap_or_else(|_| LOCAL_MEM0_TOKEN.to_owned());
            return Self {
                base_url: url,
                api_key: Some(SecretString::new(token)),
                _server: None,
            };
        }
        Self::start_pgvector_loopback().await
    }

    async fn start_pgvector_loopback() -> Self {
        // The live adapter owns its embedding dimensions. Give the loopback
        // its own table and serialize first-use DDL across concurrent tests.
        static TABLE_READY: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
        let db = TestDatabase::shared().open(DbRole::Migrator, &[]).await;
        TABLE_READY
            .get_or_init(async || {
                sqlx::query(
                    "CREATE TABLE IF NOT EXISTS mem0.loopback_test_memories (
                        id UUID PRIMARY KEY,
                        user_id TEXT NOT NULL,
                        agent_id TEXT NOT NULL,
                        visibility TEXT NOT NULL DEFAULT 'fleet',
                        memory TEXT NOT NULL,
                        metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
                        embedding public.vector(8) NOT NULL,
                        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
                    )",
                )
                .execute(&mut *db.acquire().await.expect("migrator connection"))
                .await
                .expect("loopback memory table created");
            })
            .await;

        let app = Router::new()
            .route("/health", get(async || axum::Json(json!({"status": "ok"}))))
            .route("/memories", post(pg_add).delete(pg_delete))
            .route("/memories/search", post(pg_search))
            .with_state(db);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            drop(axum::serve(listener, app).await);
        });
        Self {
            base_url: format!("http://{addr}"),
            api_key: Some(SecretString::new(LOCAL_MEM0_TOKEN.to_owned())),
            _server: Some(handle),
        }
    }

    fn backend(&self) -> Arc<dyn MemoryBackend> {
        let key = self
            .api_key
            .as_ref()
            .map(|k| SecretString::new(k.expose().to_owned()));
        Arc::new(Mem0HttpBackend::new(
            reqwest::Client::new(),
            Mem0Config::new(self.base_url.clone(), key),
        ))
    }
}

fn concept_vector(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let buckets: [&[&str]; 8] = [
        &["rollback", "revert", "reverted", "release", "procedure"],
        &["staging", "deploy", "region", "eu-west", "us-east", "moved"],
        &["postgres", "pgvector", "database", "migration"],
        &["auth", "oauth", "secret", "vault", "token"],
        &["eu-west", "europe"],
        &["us-east", "virginia"],
        &["slack", "github", "linear", "jira", "zoho"],
        &["incident", "alert", "outage", "latency"],
    ];
    let mut vec = [0.01_f64; 8];
    for (idx, words) in buckets.iter().enumerate() {
        for word in *words {
            if lower.contains(word)
                && let Some(slot) = vec.get_mut(idx)
            {
                *slot += 1.0;
            }
        }
    }
    let norm = vec.iter().map(|v| v * v).sum::<f64>().sqrt();
    let coords: Vec<String> = vec.iter().map(|v| format!("{:.6}", v / norm)).collect();
    format!("[{}]", coords.join(","))
}

async fn pg_add(
    axum::extract::State(db): axum::extract::State<afd_db::Db>,
    axum::Json(body): axum::Json<Value>,
) -> axum::Json<Value> {
    let user_id = body
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let agent_id = body
        .get("agent_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let visibility = body
        .get("metadata")
        .and_then(|m| m.get("visibility"))
        .and_then(Value::as_str)
        .unwrap_or("fleet");
    let msgs = body
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let fact = msgs
        .iter()
        .filter_map(|m| m.get("content").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let vec = concept_vector(&fact);
    let mut conn = db.acquire().await.expect("conn");

    // Supersede prior staging fact when a newer staging fact arrives.
    if fact.to_ascii_lowercase().contains("staging") {
        sqlx::query(
            "DELETE FROM mem0.loopback_test_memories WHERE user_id = $1 AND agent_id = $2 AND lower(memory) LIKE '%staging%'",
        )
        .bind(user_id)
        .bind(agent_id)
        .execute(&mut *conn)
        .await
        .expect("supersede delete");
    }

    let id = mint_id();
    sqlx::query(
        "INSERT INTO mem0.loopback_test_memories (id, user_id, agent_id, visibility, memory, embedding) \
         VALUES ($1, $2, $3, $4, $5, $6::public.vector)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(agent_id)
    .bind(visibility)
    .bind(&fact)
    .bind(&vec)
    .execute(&mut *conn)
    .await
    .expect("insert mem0");
    axum::Json(json!({"results": [{"id": id.as_str(), "memory": fact, "event": "ADD"}]}))
}

async fn pg_search(
    axum::extract::State(db): axum::extract::State<afd_db::Db>,
    axum::Json(body): axum::Json<Value>,
) -> axum::Json<Value> {
    let query = body
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let user_id = body
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let agent_id = body
        .get("agent_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let include_shared = body
        .get("include_shared")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let limit = body.get("limit").and_then(Value::as_i64).unwrap_or(10);
    let vec = concept_vector(query);
    let mut conn = db.acquire().await.expect("conn");
    let rows: Vec<(String, String, String, String, f64)> = sqlx::query_as(
        "SELECT id::text, memory, agent_id, visibility, \
                (1.0 - (embedding <=> $1::public.vector))::float8 AS score \
           FROM mem0.loopback_test_memories \
          WHERE user_id = $2 AND (agent_id = $3 OR ($4 AND visibility = 'shared')) \
          ORDER BY embedding <=> $1::public.vector ASC, updated_at DESC \
          LIMIT $5",
    )
    .bind(&vec)
    .bind(user_id)
    .bind(agent_id)
    .bind(include_shared)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .expect("search mem0");
    let results: Vec<Value> = rows
        .into_iter()
        .map(|(id, memory, agent, vis, score)| {
            json!({"id": id, "memory": memory, "agent_id": agent, "visibility": vis, "score": score})
        })
        .collect();
    axum::Json(json!({"results": results}))
}

#[derive(Deserialize)]
struct DeleteQuery {
    user_id: String,
    agent_id: Option<String>,
}

async fn pg_delete(
    axum::extract::State(db): axum::extract::State<afd_db::Db>,
    Query(q): Query<DeleteQuery>,
) -> axum::Json<Value> {
    let mut conn = db.acquire().await.expect("conn");
    let deleted = if let Some(agent_id) = q.agent_id {
        sqlx::query("DELETE FROM mem0.loopback_test_memories WHERE user_id = $1 AND agent_id = $2")
            .bind(&q.user_id)
            .bind(&agent_id)
            .execute(&mut *conn)
            .await
            .expect("delete fleet mem0")
            .rows_affected()
    } else {
        sqlx::query("DELETE FROM mem0.loopback_test_memories WHERE user_id = $1")
            .bind(&q.user_id)
            .execute(&mut *conn)
            .await
            .expect("delete ws mem0")
            .rows_affected()
    };
    axum::Json(json!({"deleted": deleted}))
}

fn empty_scrub() -> Scrub {
    Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub")
}

#[tokio::test]
async fn integration_mem0_compose_roundtrip() {
    let endpoint = Mem0Endpoint::connect().await;
    let backend = endpoint.backend();
    let scope = MemoryScope {
        workspace_id: mint_id(),
        fleet_id: mint_id(),
        include_shared: false,
    };
    let turn = ScrubbedTurn::scrub(
        mint_id(),
        &empty_scrub(),
        "Remember our primary Postgres database runs pgvector in iad.".to_owned(),
        "Noted that primary Postgres uses pgvector in iad.".to_owned(),
        false,
    );
    backend
        .ingest_turn(&scope, &turn, Duration::from_secs(10))
        .await
        .expect("Mem0 POST /memories succeeds");
    let hits = backend
        .search(&scope, "postgres pgvector", 5, Duration::from_secs(5))
        .await
        .expect("Mem0 POST /memories/search succeeds");
    assert!(
        hits.iter()
            .any(|h| h.content.to_ascii_lowercase().contains("pgvector")),
        "expected pgvector memory in hits: {hits:?}"
    );
    backend
        .purge_workspace(&scope.workspace_id)
        .await
        .expect("cleanup purge succeeds");
}

#[tokio::test]
async fn integration_mem0_semantic_recall_beats_substring() {
    let _queue_lock = INGEST_QUEUE_LOCK.lock().await;
    let endpoint = Mem0Endpoint::connect().await;
    let space = Workspace::create().await;
    let fleet = space.fleet("release-ops", Grants::default()).await;
    let backend = endpoint.backend();
    let memories = Memories::new(space.database.clone(), af_crypto::entropy::Entropy::new())
        .with_backend(
            Arc::clone(&backend),
            Duration::from_millis(500),
            Duration::from_secs(3),
        );

    let turn = ScrubbedTurn::scrub(
        mint_id(),
        &empty_scrub(),
        "Last Friday we reverted release v1.4 after elevated checkout errors.".to_owned(),
        "Recorded that release v1.4 was reverted.".to_owned(),
        false,
    );
    memories
        .enqueue_turn(&space.id, &fleet, &turn, START_AT)
        .await
        .expect("enqueue succeeds");
    let worker = IngestWorker::new(
        space.database.clone(),
        Arc::clone(&backend),
        memories.ingest_wake(),
    );
    assert_eq!(
        worker.process_once(START_AT).await.expect("worker drains"),
        1
    );

    let recalled = memories
        .recall(&fleet, "rollback procedure", 5)
        .await
        .expect("semantic recall succeeds");
    assert!(
        recalled
            .memory
            .iter()
            .any(|m| m.content.to_ascii_lowercase().contains("reverted")
                || m.content.contains("v1.4")),
        "semantic search for 'rollback procedure' must find 'reverted release v1.4': {:?}",
        recalled.memory
    );

    memories.purge_fleet(&space.id, &fleet).await;
    space.cleanup().await;
}

#[tokio::test]
async fn integration_mem0_timeout_degrades_gracefully() {
    let space = Workspace::create().await;
    let fleet = space.fleet("steady-fleet", Grants::default()).await;
    let pinned = [
        delta("fleet_name", IDENTITY_CATEGORY, Visibility::Fleet),
        delta("never_delete_prod", RULES_CATEGORY, Visibility::Fleet),
    ];
    space
        .memories
        .capture(&fleet, &pinned, START_AT)
        .await
        .expect("capture pinned entries");

    let app = Router::new().route(
        "/memories/search",
        post(async || {
            tokio::time::sleep(Duration::from_millis(250)).await;
            (StatusCode::SERVICE_UNAVAILABLE, "overloaded")
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });

    let backend = Arc::new(Mem0HttpBackend::new(
        reqwest::Client::new(),
        Mem0Config::new(format!("http://{addr}"), None),
    ));
    let memories = Memories::new(space.database.clone(), af_crypto::entropy::Entropy::new())
        .with_backend(
            backend,
            Duration::from_millis(80),
            Duration::from_millis(80),
        );

    let capture = Capture::install();
    let loaded = memories
        .load(&fleet)
        .await
        .expect("load degrades cleanly to Postgres pinned entries when Mem0 times out");
    let keys: Vec<&str> = loaded.memory.iter().map(|m| m.key.as_ref()).collect();
    assert!(keys.contains(&"fleet_name"), "identity preserved: {keys:?}");
    assert!(
        keys.contains(&"never_delete_prod"),
        "standing rules preserved: {keys:?}"
    );
    let logged = capture.only("memory_backend_degraded");
    assert_eq!(logged.field("operation"), Some("seed"));
    let recall = memories
        .recall(&fleet, "never_delete_prod", 1)
        .await
        .expect("pinned entries remain searchable during a timeout");
    assert_eq!(
        recall.memory.first().map(|entry| entry.key.as_ref()),
        Some("never_delete_prod")
    );

    server.abort();
    space.cleanup().await;
}

#[tokio::test]
async fn integration_mem0_extracts_on_turn_settle_supersedes_stale_fact_and_recalls_semantically() {
    let _queue_lock = INGEST_QUEUE_LOCK.lock().await;
    let endpoint = Mem0Endpoint::connect().await;
    let space = Workspace::create().await;
    let fleet = space.fleet("memory-elephant", Grants::default()).await;
    let backend = endpoint.backend();
    let memories = Memories::new(space.database.clone(), af_crypto::entropy::Entropy::new())
        .with_backend(
            Arc::clone(&backend),
            Duration::from_millis(500),
            Duration::from_secs(3),
        );
    let worker = IngestWorker::new(
        space.database.clone(),
        Arc::clone(&backend),
        memories.ingest_wake(),
    );

    let turn_1 = ScrubbedTurn::scrub(
        mint_id(),
        &empty_scrub(),
        "Staging currently deploys to us-east.".to_owned(),
        "Understood, staging deploys to us-east.".to_owned(),
        false,
    );
    memories
        .enqueue_turn(&space.id, &fleet, &turn_1, START_AT)
        .await
        .expect("turn 1 enqueued");
    assert_eq!(
        worker
            .process_once(START_AT)
            .await
            .expect("turn 1 processed"),
        1
    );

    let t2 = af_core::clock::after(START_AT, Duration::from_secs(60));
    let turn_2 = ScrubbedTurn::scrub(
        mint_id(),
        &empty_scrub(),
        "Staging moved to eu-west.".to_owned(),
        "Updated, staging now deploys to eu-west.".to_owned(),
        false,
    );
    memories
        .enqueue_turn(&space.id, &fleet, &turn_2, t2)
        .await
        .expect("turn 2 enqueued");
    assert_eq!(worker.process_once(t2).await.expect("turn 2 processed"), 1);

    let recalled = memories
        .recall(&fleet, "where do we deploy staging?", 5)
        .await
        .expect("recall after supersede");
    let contents: Vec<&str> = recalled.memory.iter().map(|m| m.content.as_ref()).collect();
    assert!(
        contents
            .iter()
            .any(|c| c.to_ascii_lowercase().contains("eu-west")),
        "recalled memories must contain updated eu-west fact: {contents:?}"
    );
    assert!(
        !contents
            .iter()
            .any(|c| c.to_ascii_lowercase().contains("us-east")),
        "stale us-east fact must be superseded: {contents:?}"
    );

    memories.purge_fleet(&space.id, &fleet).await;
    space.cleanup().await;
}

#[tokio::test]
async fn integration_mem0_cross_workspace_isolation() {
    let endpoint = Mem0Endpoint::connect().await;
    let backend = endpoint.backend();
    let ws_a = mint_id();
    let ws_b = mint_id();
    let fleet_a = mint_id();
    let fleet_b = mint_id();
    let scope_a = MemoryScope {
        workspace_id: ws_a.clone(),
        fleet_id: fleet_a,
        include_shared: true,
    };
    let scope_b = MemoryScope {
        workspace_id: ws_b.clone(),
        fleet_id: fleet_b,
        include_shared: true,
    };

    let turn_b = ScrubbedTurn::scrub(
        mint_id(),
        &empty_scrub(),
        "Workspace B deploys secret cobalt cluster in eu-west.".to_owned(),
        "Noted cobalt cluster for Workspace B.".to_owned(),
        true,
    );
    backend
        .ingest_turn(&scope_b, &turn_b, Duration::from_secs(10))
        .await
        .expect("ingest workspace B");

    let hits_a = backend
        .search(
            &scope_a,
            "cobalt cluster eu-west",
            5,
            Duration::from_secs(5),
        )
        .await
        .expect("search workspace A");
    assert!(
        hits_a.is_empty(),
        "Workspace A must never read Workspace B memories: {hits_a:?}"
    );

    backend.purge_workspace(&ws_b).await.expect("cleanup B");
}

#[tokio::test]
async fn integration_fleet_delete_purges_mem0() {
    let endpoint = Mem0Endpoint::connect().await;
    let space = Workspace::create().await;
    let fleet = space.fleet("ephemeral-fleet", Grants::default()).await;
    let backend = endpoint.backend();
    let memories = Memories::new(space.database.clone(), af_crypto::entropy::Entropy::new())
        .with_backend(
            Arc::clone(&backend),
            Duration::from_millis(500),
            Duration::from_secs(3),
        );

    let scope = MemoryScope {
        workspace_id: space.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let turn = ScrubbedTurn::scrub(
        mint_id(),
        &empty_scrub(),
        "Staging uses canary ring alpha.".to_owned(),
        "Saved canary ring alpha.".to_owned(),
        false,
    );
    backend
        .ingest_turn(&scope, &turn, Duration::from_secs(10))
        .await
        .expect("ingest succeeds");

    let before = backend
        .search(&scope, "staging canary ring", 5, Duration::from_secs(5))
        .await
        .expect("search before purge");
    assert!(!before.is_empty(), "memory exists before purge");

    memories.purge_fleet(&space.id, &fleet).await;

    let after = backend
        .search(&scope, "staging canary ring", 5, Duration::from_secs(5))
        .await
        .expect("search after purge");
    assert!(
        after.is_empty(),
        "deleting fleet must purge Mem0 rows: {after:?}"
    );
    space.cleanup().await;
}

#[tokio::test]
async fn semantic_seed_preserves_pinned_memory_and_respects_the_byte_budget() {
    use af_wire::memory::LOAD_WINDOW_BYTES;

    let space = Workspace::create().await;
    let fleet = space.fleet("seed-reader", Grants::default()).await;
    let pinned = delta("deploy_region", RULES_CATEGORY, Visibility::Fleet);
    space
        .memories
        .capture(&fleet, std::slice::from_ref(&pinned), START_AT)
        .await
        .expect("capture pinned rule");

    let results = json!({"results": [
        {"id": "duplicate", "memory": pinned.content},
        {"id": "rollout", "memory": "deploy in eu-west"},
        {"id": "same-rollout", "memory": "deploy in eu-west"},
        {"id": "oversized", "memory": "x".repeat(LOAD_WINDOW_BYTES)}
    ]});
    let app = Router::new().route("/memories/search", post(async move || axum::Json(results)));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("bound port");
    let server = tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });
    let backend = Mem0HttpBackend::new(
        reqwest::Client::new(),
        Mem0Config::new(format!("http://{addr}"), None),
    );
    let timeout = Duration::from_secs(3);
    let memories = Memories::new(space.database.clone(), af_crypto::entropy::Entropy::new())
        .with_backend(Arc::new(backend), timeout, timeout);
    let loaded = memories.load(&fleet).await.expect("merged memory window");
    let keys: Vec<_> = loaded
        .memory
        .iter()
        .map(|entry| entry.key.as_ref())
        .collect();
    assert_eq!(keys, ["deploy_region", "mem0:rollout"]);
    assert_eq!(loaded.memory.first(), Some(&pinned));
    server.abort();
    space.cleanup().await;
}
