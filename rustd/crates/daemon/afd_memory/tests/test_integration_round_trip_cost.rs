//! Live Postgres `pg_stat_statements`, `pg_prepared_statements`, and per-pool
//! `Db::acquires()` proofs for memory role-switch, ingest, and search round-trip budgets:
//! 1. Batched `BEGIN; SET LOCAL ROLE memory_runtime` (and `hnsw.iterative_scan`)
//!    with zero separate prepared `SET LOCAL` statements;
//! 2. Folded `IngestWorker` empty-wake (`claim` + `next_due`) and post-ingest
//!    (`complete` + `claim`/`next_due`) transactions without stranding jobs on
//!    `BATCH_LIMIT` or mid-drain cancellation;
//! 3. Unified `PgStore::search` (`UNION ALL` in one statement).
#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "integration cost proofs drive loopback stub and fail loudly on unmet preconditions"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_secrets::Scrub;
use af_wire::memory::{MemoryDelta, PINNED_CATEGORY, Visibility};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database, transactions_begun};
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, PgHybridBackend, StaticKeySource,
};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories, Owner, PgStore};
use async_trait::async_trait;
use jiff::Timestamp;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::test_integration_hybrid::{INGEST_QUEUE_LOCK, start_stub};
use crate::test_integration_ingest_wake::scrubbed_turn;

const AT: Timestamp = Timestamp::constant(1_766_000_000, 0);

struct CountedFixture {
    lane: TestDatabase,
    owner: Db,
    seed_api: Db,
    workspace_id: Uuid7,
    reader_id: Uuid7,
    writer_id: Uuid7,
}

impl CountedFixture {
    async fn create() -> Self {
        let (lane, owner) = counted_database().await;
        let seed_api = lane.open(DbRole::Api, &[]).await;
        let (tenant_id, workspace_id, reader_id, writer_id) =
            (mint_id(), mint_id(), mint_id(), mint_id());
        let mut conn = owner.acquire().await.expect("owner conn");
        TenantSeed::new(&tenant_id)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace_id, &tenant_id)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&reader_id, &workspace_id, &tenant_id, "active")
            .name("cost-reader")
            .memory(true, false)
            .insert(&mut *conn)
            .await
            .expect("seed reader fleet");
        FleetSeed::new(&writer_id, &workspace_id, &tenant_id, "active")
            .name("cost-writer")
            .memory(false, true)
            .insert(&mut *conn)
            .await
            .expect("seed writer fleet");
        drop(conn);
        Self {
            lane,
            owner,
            seed_api,
            workspace_id,
            reader_id,
            writer_id,
        }
    }

    async fn open_single_api_pool(&self) -> Db {
        self.lane
            .open(
                DbRole::Api,
                &[
                    ("DATABASE_POOL_SIZE_API", "1"),
                    ("DATABASE_MIN_POOL_SIZE_API", "1"),
                ],
            )
            .await
    }

    async fn cleanup(self) {
        self.seed_api.close().await;
        self.owner.close().await;
        self.lane.cleanup().await;
    }
}

async fn prepared_statements(db: &Db) -> Vec<String> {
    let mut conn = db.acquire().await.expect("probe conn");
    sqlx::query_scalar("SELECT statement FROM pg_prepared_statements")
        .persistent(false)
        .fetch_all(&mut *conn)
        .await
        .expect("pg_prepared_statements")
}

fn assert_no_prepared_set_local(prepared: &[String]) {
    assert!(
        !prepared.iter().any(|s| s.contains("SET LOCAL ROLE")),
        "SET LOCAL ROLE must be batched on BEGIN, not prepared separately: {prepared:?}"
    );
    assert!(
        !prepared.iter().any(|s| s.contains("hnsw.iterative_scan")),
        "SET LOCAL hnsw.iterative_scan must be batched on BEGIN, not prepared separately: {prepared:?}"
    );
}

#[derive(Debug)]
struct CountingBackend {
    ingested: AtomicUsize,
    cancel_after_first: Option<CancellationToken>,
}

#[async_trait]
impl MemoryBackend for CountingBackend {
    fn name(&self) -> &'static str {
        "counting_cost"
    }

    async fn search(
        &self,
        _scope: &MemoryScope,
        _query: &str,
        _limit: usize,
        _timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        Ok(Vec::new())
    }

    async fn ingest_turn(
        &self,
        _scope: &MemoryScope,
        _turn: &ScrubbedTurn,
        _timeout: Duration,
    ) -> Result<(), BackendError> {
        self.ingested.fetch_add(1, Ordering::SeqCst);
        if let Some(token) = &self.cancel_after_first {
            token.cancel();
        }
        Ok(())
    }

    async fn purge_fleet(&self, _ws: &Uuid7, _fleet: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }

    async fn purge_workspace(&self, _ws: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

async fn seed_delta(
    memories: &Memories,
    fleet: &Uuid7,
    key: &str,
    content: &str,
    visibility: Visibility,
    offset_secs: u64,
) {
    let entry = MemoryDelta {
        key: Cow::Borrowed(key),
        content: Cow::Borrowed(content),
        category: Cow::Borrowed(PINNED_CATEGORY),
        visibility,
    };
    let at = af_core::clock::after(AT, Duration::from_secs(offset_secs));
    memories
        .capture(fleet, &[entry], at)
        .await
        .expect("seed delta");
}

async fn seed_search_entries(fixture: &CountedFixture) {
    let seeder = Memories::new(fixture.seed_api.clone(), Entropy::new());
    let rows = [
        // Own entries: key-match is oldest so ordering proves key_match DESC precedes updated_at DESC.
        (
            &fixture.reader_id,
            "deploy_own_key",
            "unrelated body",
            Visibility::Fleet,
            0,
        ),
        (
            &fixture.reader_id,
            "own_old",
            "deploy early",
            Visibility::Fleet,
            1,
        ),
        (
            &fixture.reader_id,
            "own_new",
            "deploy late",
            Visibility::Fleet,
            2,
        ),
        // Shared entries + one private entry on writer (must never appear).
        (
            &fixture.writer_id,
            "deploy_shared_key",
            "unrelated shared body",
            Visibility::Workspace,
            0,
        ),
        (
            &fixture.writer_id,
            "shared_old",
            "deploy shared early",
            Visibility::Workspace,
            1,
        ),
        (
            &fixture.writer_id,
            "shared_new",
            "deploy shared late",
            Visibility::Workspace,
            2,
        ),
        (
            &fixture.writer_id,
            "deploy_private_writer",
            "deploy secret",
            Visibility::Fleet,
            3,
        ),
    ];
    for (fleet, key, content, visibility, offset) in rows {
        seed_delta(&seeder, fleet, key, content, visibility, offset).await;
    }
}

async fn assert_counted_search(
    fixture: &CountedFixture,
    api: &Db,
    reads: bool,
    expected_keys: &[&str],
) {
    let store = PgStore::new(api.clone(), Entropy::new());
    let owner = Owner {
        workspace: &fixture.workspace_id,
        fleet: &fixture.reader_id,
    };
    let acq_before = api.acquires();
    let begun_before = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    let rows = store
        .search(owner, reads, "deploy", 2)
        .await
        .expect("unified search");
    let obs = window.close().await;
    let begun = transactions_begun(&fixture.owner).await - begun_before;
    let acquires = api.acquires() - acq_before;

    let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys, expected_keys);
    assert_eq!(acquires, 1, "PgStore::search acquires once");
    assert_eq!(begun, 1, "PgStore::search opens one transaction");
    assert_eq!(
        obs.calls_containing("memory.entries"),
        1,
        "PgStore::search(reads={reads}) runs 1 UNION ALL query: {:?}",
        obs.statements()
    );
    assert_no_prepared_set_local(&prepared_statements(api).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_pg_store_search_unified_query_ordering_and_batched_role() {
    let fixture = CountedFixture::create().await;
    seed_search_entries(&fixture).await;
    let api = fixture.open_single_api_pool().await;

    assert_counted_search(
        &fixture,
        &api,
        true,
        &[
            "deploy_own_key",
            "own_new",
            "deploy_shared_key",
            "shared_new",
        ],
    )
    .await;
    assert_counted_search(&fixture, &api, false, &["deploy_own_key", "own_new"]).await;

    api.close().await;
    fixture.cleanup().await;
}

async fn enqueue_turns(fixture: &CountedFixture, count: usize, prefix: &str) {
    let seeder = Memories::new(fixture.seed_api.clone(), Entropy::new());
    for i in 0..count {
        let at = af_core::clock::after(AT, Duration::from_secs(u64::try_from(i).unwrap_or(0)));
        seeder
            .enqueue_turn(
                &fixture.workspace_id,
                &fixture.reader_id,
                &scrubbed_turn(mint_id(), &format!("{prefix}-{i}")),
                at,
            )
            .await
            .expect("enqueue turn");
    }
}

async fn assert_live_wake_costs(
    fixture: &CountedFixture,
    api: &Db,
    backend: &Arc<CountingBackend>,
) {
    let wake = Arc::new(Notify::new());
    let live_worker = IngestWorker::new(
        api.clone(),
        Arc::clone(backend) as Arc<dyn MemoryBackend>,
        Arc::clone(&wake),
    );
    let token = CancellationToken::new();
    let before_boot = api.acquires();
    let task = tokio::spawn(live_worker.run_with_wake(None, token.clone()));
    let boot_deadline = Instant::now() + Duration::from_secs(3);
    while api.acquires() == before_boot {
        assert!(Instant::now() < boot_deadline, "initial idle pass ran");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(40)).await;

    // Empty wake pulse -> exactly 1 acquire / 1 tx.
    let acq_empty = api.acquires();
    let begun_empty = transactions_begun(&fixture.owner).await;
    wake.notify_one();
    let deadline = Instant::now() + Duration::from_secs(3);
    while api.acquires() == acq_empty {
        assert!(Instant::now() < deadline, "empty wake did not run");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(api.acquires() - acq_empty, 1, "empty wake uses 1 acquire");
    assert_eq!(transactions_begun(&fixture.owner).await - begun_empty, 1);

    // 1-turn wake pulse -> exactly 2 acquires / 2 txs (skips separate probe_idle).
    let count_before = backend.ingested.load(Ordering::SeqCst);
    enqueue_turns(fixture, 1, "live-one").await;
    let acq_one = api.acquires();
    let begun_one = transactions_begun(&fixture.owner).await;
    wake.notify_one();
    let deadline = Instant::now() + Duration::from_secs(3);
    while backend.ingested.load(Ordering::SeqCst) == count_before {
        assert!(Instant::now() < deadline, "1-turn wake did not ingest");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    while api.acquires() < acq_one + 2 {
        assert!(Instant::now() < deadline, "completion tx did not finish");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(api.acquires() - acq_one, 2, "1-turn wake uses 2 acquires");
    assert_eq!(transactions_begun(&fixture.owner).await - begun_one, 2);
    assert_no_prepared_set_local(&prepared_statements(api).await);

    token.cancel();
    task.await.expect("worker stopped cleanly");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_ingest_worker_folds_empty_wake_and_complete_next() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let fixture = CountedFixture::create().await;
    let api = fixture.open_single_api_pool().await;
    let backend = Arc::new(CountingBackend {
        ingested: AtomicUsize::new(0),
        cancel_after_first: None,
    });
    let worker = IngestWorker::new(
        api.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );
    let run_at = af_core::clock::after(AT, Duration::from_secs(60));

    // 1. Empty process_once: 1 acquire, 1 tx (CLAIM + NEXT_DUE folded), 0 prepared SET LOCAL ROLE.
    let acq0 = api.acquires();
    let begun0 = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    assert_eq!(worker.process_once(run_at).await.expect("empty drain"), 0);
    let obs = window.close().await;
    assert_eq!(api.acquires() - acq0, 1, "empty pass uses 1 pool acquire");
    assert_eq!(transactions_begun(&fixture.owner).await - begun0, 1);
    assert_eq!(
        obs.calls_containing("memory.ingest_jobs"),
        2,
        "CLAIM + NEXT_DUE in one tx: {:?}",
        obs.statements()
    );
    assert_no_prepared_set_local(&prepared_statements(&api).await);

    // 2. 1-turn process_once: 2 acquires, 2 txs (CLAIM; then COMPLETE + CLAIM + NEXT_DUE).
    enqueue_turns(&fixture, 1, "single").await;
    let acq1 = api.acquires();
    let begun1 = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    assert_eq!(worker.process_once(run_at).await.expect("1-turn drain"), 1);
    let obs = window.close().await;
    assert_eq!(api.acquires() - acq1, 2, "1-turn cycle uses 2 acquires");
    assert_eq!(transactions_begun(&fixture.owner).await - begun1, 2);
    assert_eq!(
        obs.calls_containing("memory.ingest_jobs"),
        4,
        "CLAIM + COMPLETE + CLAIM + NEXT_DUE: {:?}",
        obs.statements()
    );
    assert_no_prepared_set_local(&prepared_statements(&api).await);

    // 3. 2-turn process_once: 3 acquires, 3 txs.
    enqueue_turns(&fixture, 2, "pair").await;
    let acq2 = api.acquires();
    let begun2 = transactions_begun(&fixture.owner).await;
    assert_eq!(worker.process_once(run_at).await.expect("2-turn drain"), 2);
    assert_eq!(api.acquires() - acq2, 3, "2-turn cycle uses 3 acquires");
    assert_eq!(transactions_begun(&fixture.owner).await - begun2, 3);

    // 4. Live run_with_wake empty wake (1 acquire) + 1-turn wake (2 acquires).
    assert_live_wake_costs(&fixture, &api, &backend).await;

    api.close().await;
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_ingest_worker_never_strands_job_on_batch_limit_or_cancel() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let fixture = CountedFixture::create().await;
    let api = fixture.open_single_api_pool().await;
    let run_at = af_core::clock::after(AT, Duration::from_secs(60));

    // 1. 9 queued turns (> BATCH_LIMIT = 8): 8 completed, 9th left unclaimed.
    enqueue_turns(&fixture, 9, "batch").await;
    let backend = Arc::new(CountingBackend {
        ingested: AtomicUsize::new(0),
        cancel_after_first: None,
    });
    let worker = IngestWorker::new(
        api.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );
    assert_eq!(
        worker.process_once(run_at).await.expect("capped batch"),
        8,
        "stops at BATCH_LIMIT"
    );
    let (completed, unclaimed_pending): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE completed_at IS NOT NULL), \
                count(*) FILTER (WHERE completed_at IS NULL AND claimed_at IS NULL) \
           FROM memory.ingest_jobs",
    )
    .fetch_one(&mut *fixture.owner.acquire().await.expect("owner conn"))
    .await
    .expect("job counts");
    assert_eq!((completed, unclaimed_pending), (8, 1));
    assert_eq!(
        worker.process_once(run_at).await.expect("remaining turn"),
        1
    );

    // 2. 2 queued turns, cancelled during turn 1: turn 1 completes, turn 2 stays unclaimed.
    enqueue_turns(&fixture, 2, "cancel").await;
    let stop = CancellationToken::new();
    let cancelling = Arc::new(CountingBackend {
        ingested: AtomicUsize::new(0),
        cancel_after_first: Some(stop.clone()),
    });
    let cancel_worker = IngestWorker::new(
        api.clone(),
        Arc::clone(&cancelling) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );
    cancel_worker.run(stop).await;
    assert_eq!(cancelling.ingested.load(Ordering::SeqCst), 1);

    let (completed_after, unclaimed_after, stranded): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE completed_at IS NOT NULL), \
                count(*) FILTER (WHERE completed_at IS NULL AND claimed_at IS NULL), \
                count(*) FILTER (WHERE completed_at IS NULL AND claimed_at IS NOT NULL) \
           FROM memory.ingest_jobs",
    )
    .fetch_one(&mut *fixture.owner.acquire().await.expect("owner conn"))
    .await
    .expect("cancel job counts");
    assert_eq!(
        (completed_after, unclaimed_after, stranded),
        (10, 1, 0),
        "turn 2 must never be claimed or stranded when cancelled during turn 1"
    );

    api.close().await;
    fixture.cleanup().await;
}

fn build_hybrid(db: Db, base_url: String, with_key: bool) -> PgHybridBackend {
    let key = if with_key {
        StaticKeySource::some(SecretString::new("test-key".to_owned()))
    } else {
        StaticKeySource::none()
    };
    PgHybridBackend::new(
        db,
        Entropy::new(),
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client"),
        HybridConfig {
            openai_base_url: base_url,
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::new(key),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_hybrid_batches_begin_role_and_hnsw_guc() {
    let (base_url, _state, _stub) = start_stub().await;
    let fixture = CountedFixture::create().await;
    let scope = MemoryScope {
        workspace_id: fixture.workspace_id.clone(),
        fleet_id: fixture.reader_id.clone(),
        include_shared: false,
    };
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    // Seed one fact through `seed_api` so `read_api` has never prepared `ASSUME_MEMORY_ROLE`.
    let seed_backend = build_hybrid(fixture.seed_api.clone(), base_url.clone(), true);
    let seed_turn = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Staging runs in eu-west.".into(),
        "Noted.".into(),
        false,
    );
    seed_backend
        .ingest_turn(&scope, &seed_turn, Duration::from_secs(5))
        .await
        .expect("seed fact");

    let read_api = fixture.open_single_api_pool().await;
    let hybrid = build_hybrid(read_api.clone(), base_url.clone(), true);
    let fts_only = build_hybrid(read_api.clone(), base_url, false);

    // 1. search_hybrid: 1 acquire, 1 BEGIN (batched ROLE + HNSW), 0 prepared SET LOCAL.
    let acq = read_api.acquires();
    let begun = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    let hits = hybrid
        .search(&scope, "staging region", 5, Duration::from_secs(5))
        .await
        .expect("search_hybrid");
    let obs = window.close().await;
    assert!(hits.iter().any(|h| h.content == "Staging runs in eu-west."));
    assert_eq!(read_api.acquires() - acq, 1);
    assert_eq!(transactions_begun(&fixture.owner).await - begun, 1);
    assert_eq!(obs.calls_containing("memory.entries"), 1);
    assert_eq!(obs.calls_containing("hnsw.iterative_scan"), 1);
    assert_no_prepared_set_local(&prepared_statements(&read_api).await);

    // 2. offered_facts (noop ingest with embedding): 1 acquire, 1 BEGIN (batched ROLE + HNSW).
    let noop_turn = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Nothing changed today.".into(),
        "Ack.".into(),
        false,
    );
    let acq = read_api.acquires();
    let begun = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    hybrid
        .ingest_turn(&scope, &noop_turn, Duration::from_secs(5))
        .await
        .expect("offered_facts noop ingest");
    let obs = window.close().await;
    assert_eq!(read_api.acquires() - acq, 1);
    assert_eq!(transactions_begun(&fixture.owner).await - begun, 1);
    assert_eq!(obs.calls_containing("memory.entries"), 1);
    assert_eq!(obs.calls_containing("hnsw.iterative_scan"), 1);
    assert_no_prepared_set_local(&prepared_statements(&read_api).await);

    // 3. search_fts: 1 acquire, 1 BEGIN (batched ROLE, no HNSW GUC), 0 prepared SET LOCAL.
    let acq = read_api.acquires();
    let begun = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    let fts_hits = fts_only
        .search(&scope, "staging", 5, Duration::from_secs(5))
        .await
        .expect("search_fts");
    let obs = window.close().await;
    assert!(
        fts_hits
            .iter()
            .any(|h| h.content == "Staging runs in eu-west.")
    );
    assert_eq!(read_api.acquires() - acq, 1);
    assert_eq!(transactions_begun(&fixture.owner).await - begun, 1);
    assert_eq!(obs.calls_containing("memory.entries"), 1);
    assert_eq!(obs.calls_containing("hnsw.iterative_scan"), 0);
    assert_no_prepared_set_local(&prepared_statements(&read_api).await);

    read_api.close().await;
    fixture.cleanup().await;
}
