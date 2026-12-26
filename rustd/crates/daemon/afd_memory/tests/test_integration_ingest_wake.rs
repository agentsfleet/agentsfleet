//! Zero-idle-poll `memory:ingest` cross-replica NATS wake, exact
//! backoff retry, claim-hold expiry reclaim, and `Received::Gap` recovery.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_secrets::Scrub;
use afd_bus::{Received, Subject};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use async_trait::async_trait;
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Default)]
struct ScriptedBackend {
    fail_first: AtomicUsize,
    calls: AtomicUsize,
    ingested_turns: Mutex<Vec<Uuid7>>,
}

impl ScriptedBackend {
    async fn count_turn(&self, turn_id: &Uuid7) -> usize {
        self.ingested_turns
            .lock()
            .await
            .iter()
            .filter(|id| *id == turn_id)
            .count()
    }
}

#[async_trait]
impl MemoryBackend for ScriptedBackend {
    fn name(&self) -> &'static str {
        "scripted"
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
        turn: &ScrubbedTurn,
        _timeout: Duration,
    ) -> Result<(), BackendError> {
        let attempt = self.calls.fetch_add(1, Ordering::SeqCst);
        if attempt < self.fail_first.load(Ordering::SeqCst) {
            return Err(BackendError::Unavailable("transient error".to_owned()));
        }
        self.ingested_turns
            .lock()
            .await
            .push(turn.turn_id().clone());
        Ok(())
    }

    async fn purge_fleet(&self, _ws: &Uuid7, _fleet: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }

    async fn purge_workspace(&self, _ws: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

pub(crate) struct IsolatedFixture {
    lane: TestDatabase,
    owner: afd_db::Db,
    pub(crate) database: afd_db::Db,
    pub(crate) workspace_id: Uuid7,
    pub(crate) fleet_id: Uuid7,
}

impl IsolatedFixture {
    pub(crate) async fn create() -> Self {
        let lane = TestDatabase::create().await;
        let owner = lane.open(DbRole::Migrator, &[]).await;
        afd_db::migrate::Migrator::new()
            .run(&owner)
            .await
            .expect("migrate isolated db");
        let (tenant_id, workspace_id, fleet_id) = (mint_id(), mint_id(), mint_id());
        let mut conn = owner.acquire().await.expect("owner conn");
        TenantSeed::new(&tenant_id)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace_id, &tenant_id)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&fleet_id, &workspace_id, &tenant_id, "active")
            .insert(&mut *conn)
            .await
            .expect("seed fleet");
        let database = lane.open(DbRole::Api, &[]).await;
        Self {
            lane,
            owner,
            database,
            workspace_id,
            fleet_id,
        }
    }

    /// Settles `turn`, saying `text`, through `replica`.
    async fn enqueue(&self, replica: &Memories, turn: &Uuid7, text: &str) {
        let turn = scrubbed_turn(turn.clone(), text);
        let now = af_core::clock::now();
        replica
            .enqueue_turn(&self.workspace_id, &self.fleet_id, &turn, now)
            .await
            .expect("enqueue the turn");
    }

    pub(crate) async fn cleanup(self) {
        self.database.close().await;
        self.owner.close().await;
        self.lane.cleanup().await;
    }
}

pub(crate) fn scrubbed_turn(turn_id: Uuid7, text: &str) -> ScrubbedTurn {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    ScrubbedTurn::scrub(turn_id, &scrub, text.to_owned(), "noted".to_owned(), false)
}

async fn seed_crashed_claim(db: &afd_db::Db, workspace: &Uuid7, fleet: &Uuid7, turn: &Uuid7) {
    let payload = format!(
        r#"{{"turn_id":"{}","user_message":"reclaim crashed claim","assistant_message":"ok","shared":false,"forgotten":[]}}"#,
        turn.as_str()
    );
    let mut conn = db.acquire().await.expect("claim conn");
    sqlx::query("SET ROLE memory_runtime")
        .execute(&mut *conn)
        .await
        .expect("set role");
    sqlx::query(
        "INSERT INTO memory.ingest_jobs \
         (id, fleet_id, workspace_id, turn_id, payload_json, attempt_count, \
          next_attempt_at, claimed_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 0, now() - interval '60 seconds', \
                 now() - interval '62.8 seconds', now(), now())",
    )
    .bind(mint_id())
    .bind(fleet)
    .bind(workspace)
    .bind(turn)
    .bind(&payload)
    .execute(&mut *conn)
    .await
    .expect("seed crashed claim");
    sqlx::query("RESET ROLE")
        .execute(&mut *conn)
        .await
        .expect("reset role");
}

async fn wait_for_turn_count(
    backend: &ScriptedBackend,
    turn: &Uuid7,
    timeout: Duration,
    label: &str,
) {
    let deadline = Instant::now() + timeout;
    while backend.count_turn(turn).await == 0 {
        assert!(Instant::now() < deadline, "{label}");
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

/// The database is new, so no job is due and the worker sleeps with no timer:
/// only the wake a second listener hears too can have it claim the turn.
async fn assert_one_wake_claims(
    replica_a: &Memories,
    fixture: &IsolatedFixture,
    bus: &afd_bus::Handle,
    backend: &ScriptedBackend,
) {
    let mut heard = bus
        .subscribe(&Subject::MemoryIngestWake)
        .await
        .expect("listen");
    let turn_fast = mint_id();
    assert_eq!(backend.calls.load(Ordering::SeqCst), 0, "nothing was due");
    fixture
        .enqueue(replica_a, &turn_fast, "cross-replica fast wake")
        .await;
    wait_for_turn_count(backend, &turn_fast, Duration::from_secs(2), "no wake").await;
    let wake = heard.recv().await.expect("the wake");
    assert!(matches!(wake, Received::Message(_)), "{wake:?}");
    let another = tokio::time::timeout(Duration::from_millis(50), heard.recv()).await;
    assert!(another.is_err(), "one turn sends one wake: {another:?}");
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1, "claimed once");
}

async fn assert_backoff_retry(
    replica_a: &Memories,
    fixture: &IsolatedFixture,
    backend: &ScriptedBackend,
) {
    backend
        .fail_first
        .store(backend.calls.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
    let turn_retry = mint_id();
    fixture
        .enqueue(replica_a, &turn_retry, "retry on backoff")
        .await;
    wait_for_turn_count(
        backend,
        &turn_retry,
        Duration::from_secs(6),
        "backoff retry failed",
    )
    .await;
    assert_eq!(backend.count_turn(&turn_retry).await, 1);
}

async fn assert_claim_reclaim(
    fixture: &IsolatedFixture,
    bus: &afd_bus::Handle,
    backend: &ScriptedBackend,
) {
    let turn_reclaim = mint_id();
    seed_crashed_claim(
        &fixture.database,
        &fixture.workspace_id,
        &fixture.fleet_id,
        &turn_reclaim,
    )
    .await;
    bus.publish(&Subject::MemoryIngestWake, "")
        .await
        .expect("publish wake");
    wait_for_turn_count(
        backend,
        &turn_reclaim,
        Duration::from_secs(3),
        "claim not reclaimed",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        backend.count_turn(&turn_reclaim).await,
        1,
        "reclaimed exactly once"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_memory_ingest_nats_wake_backoff_and_claim_reclaim() {
    let _guard = crate::test_integration_hybrid::INGEST_QUEUE_LOCK
        .lock()
        .await;
    let fixture = IsolatedFixture::create().await;
    let namespace = format!("memwake-{}", mint_id().as_str().replace('-', ""));
    let bus = afd_bus::test_util::lane_in(&namespace)
        .await
        .expect("isolated lane bus");
    let wake_sub = bus
        .subscribe(&Subject::MemoryIngestWake)
        .await
        .expect("subscribe wake");

    let replica_a = Memories::new(fixture.database.clone(), Entropy::new()).with_bus(bus.clone());
    let backend = Arc::new(ScriptedBackend::default());
    let worker = IngestWorker::new(
        fixture.database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    )
    // Three calls of a second and the minute's margin: a claim is held 63 s.
    .with_timeout(Duration::from_secs(1));
    let token = CancellationToken::new();
    let task = tokio::spawn(worker.run_with_wake(Some(wake_sub), token.clone()));
    tokio::time::sleep(Duration::from_millis(80)).await;

    assert_one_wake_claims(&replica_a, &fixture, &bus, &backend).await;
    assert_backoff_retry(&replica_a, &fixture, &backend).await;
    assert_claim_reclaim(&fixture, &bus, &backend).await;

    token.cancel();
    task.await.expect("worker stops cleanly");
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_memory_ingest_recovers_on_nats_gap() {
    let _guard = crate::test_integration_hybrid::INGEST_QUEUE_LOCK
        .lock()
        .await;
    let fixture = IsolatedFixture::create().await;
    let (bus, server) = afd_bus::test_util::detached().expect("detached bus");
    let wake_sub = bus
        .subscribe(&Subject::MemoryIngestWake)
        .await
        .expect("subscribe");
    let backend = Arc::new(ScriptedBackend::default());
    let worker = IngestWorker::new(
        fixture.database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );
    let token = CancellationToken::new();
    let task = tokio::spawn(worker.run_with_wake(Some(wake_sub), token.clone()));
    tokio::time::sleep(Duration::from_millis(80)).await;

    let writer = Memories::new(fixture.database.clone(), Entropy::new())
        .with_bus(afd_bus::test_util::unreachable());
    let turn_gap = mint_id();
    fixture
        .enqueue(&writer, &turn_gap, "recover via bus gap")
        .await;

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        backend.count_turn(&turn_gap).await,
        0,
        "0 polling when wake dropped"
    );
    server.gap(&Subject::MemoryIngestWake);
    wait_for_turn_count(
        &backend,
        &turn_gap,
        Duration::from_secs(2),
        "did not recover on Gap",
    )
    .await;

    token.cancel();
    task.await.expect("worker stops cleanly");
    fixture.cleanup().await;
}
