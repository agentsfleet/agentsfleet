//! Dimensions 3.2 & 3.3 (`M270_001`): zero-idle-poll `memory:ingest` cross-replica
//! NATS wake (< 200ms), exact backoff retry, 60s lease expiry reclaim, and `Received::Gap` recovery.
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
use afd_bus::Subject;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use async_trait::async_trait;
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
struct ScriptedBackend {
    fail_first: AtomicUsize,
    calls: AtomicUsize,
    ingested_turns: Mutex<Vec<Uuid7>>,
}

impl ScriptedBackend {
    fn new(fail_first: usize) -> Self {
        Self {
            fail_first: AtomicUsize::new(fail_first),
            calls: AtomicUsize::new(0),
            ingested_turns: Mutex::new(Vec::new()),
        }
    }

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

struct IsolatedFixture {
    lane: TestDatabase,
    owner: afd_db::Db,
    database: afd_db::Db,
    workspace_id: Uuid7,
    fleet_id: Uuid7,
}

impl IsolatedFixture {
    async fn create() -> Self {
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

    async fn cleanup(self) {
        self.database.close().await;
        self.owner.close().await;
        self.lane.cleanup().await;
    }
}

fn scrubbed_turn(turn_id: Uuid7, text: &str) -> ScrubbedTurn {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    ScrubbedTurn::scrub(turn_id, &scrub, text.to_owned(), "noted".to_owned(), false)
}

async fn seed_crashed_lease(db: &afd_db::Db, workspace: &Uuid7, fleet: &Uuid7, turn: &Uuid7) {
    let payload = serde_json::json!({
        "turn_id": turn.as_str(),
        "user_message": "reclaim crashed lease",
        "assistant_message": "ok",
        "shared": false
    })
    .to_string();
    let mut conn = db.acquire().await.expect("lease conn");
    sqlx::query("SET ROLE memory_runtime")
        .execute(&mut *conn)
        .await
        .expect("set role");
    sqlx::query(
        "INSERT INTO memory.ingest_jobs \
         (id, fleet_id, workspace_id, turn_id, payload_json, attempt_count, \
          next_attempt_at, claimed_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 0, now() - interval '60 seconds', \
                 now() - interval '59.8 seconds', now(), now())",
    )
    .bind(mint_id())
    .bind(fleet)
    .bind(workspace)
    .bind(turn)
    .bind(&payload)
    .execute(&mut *conn)
    .await
    .expect("seed crashed lease");
    sqlx::query("RESET ROLE")
        .execute(&mut *conn)
        .await
        .expect("reset role");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_memory_ingest_nats_wake_backoff_and_lease_reclaim() {
    let fixture = IsolatedFixture::create().await;
    let namespace = format!("memwake-{}", mint_id().as_str().replace('-', ""));
    let bus = afd_bus::test_util::lane_in(&namespace)
        .await
        .expect("isolated lane bus");
    let wake_sub = bus
        .subscribe(&Subject::MemoryIngestWake)
        .await
        .expect("subscribe memory ingest wake");

    // Replica A enqueues with its own local `Notify` (not shared with Replica B),
    // proving cross-replica NATS wake delivers pickup in < 200ms.
    let replica_a = Memories::new(fixture.database.clone(), Entropy::new()).with_bus(bus.clone());
    let backend = Arc::new(ScriptedBackend::new(0));
    let worker = IngestWorker::new(
        fixture.database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );

    let token = CancellationToken::new();
    let task = tokio::spawn(worker.run_with_wake(Some(wake_sub), token.clone()));
    tokio::time::sleep(Duration::from_millis(80)).await;

    let turn_fast = mint_id();
    let started = Instant::now();
    replica_a
        .enqueue_turn(
            &fixture.workspace_id,
            &fixture.fleet_id,
            &scrubbed_turn(turn_fast.clone(), "cross-replica fast wake"),
            af_core::clock::now(),
        )
        .await
        .expect("enqueue fast turn");
    let deadline = Instant::now() + Duration::from_secs(2);
    while backend.count_turn(&turn_fast).await == 0 {
        assert!(
            Instant::now() < deadline,
            "cross-replica NATS wake timed out"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(200),
        "cross-replica NATS wake must pick up job in < 200ms, took {elapsed:?}"
    );

    // Backoff retry: inject 1 transient failure so the worker schedules `next_attempt_at` (+2s)
    // and wakes ONCE at `next_attempt_at` without a 2s idle poll.
    backend
        .fail_first
        .store(backend.calls.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
    let turn_retry = mint_id();
    replica_a
        .enqueue_turn(
            &fixture.workspace_id,
            &fixture.fleet_id,
            &scrubbed_turn(turn_retry.clone(), "retry on backoff"),
            af_core::clock::now(),
        )
        .await
        .expect("enqueue retry turn");
    let retry_deadline = Instant::now() + Duration::from_secs(6);
    while backend.count_turn(&turn_retry).await == 0 {
        assert!(
            Instant::now() < retry_deadline,
            "backoff retry did not fire"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(backend.count_turn(&turn_retry).await, 1);

    // Crashed-replica 60s lease expiry: insert a row claimed 59.8s ago and verify
    // the worker reclaims it ONCE right after the 60s lease expires.
    let turn_lease = mint_id();
    seed_crashed_lease(
        &fixture.database,
        &fixture.workspace_id,
        &fixture.fleet_id,
        &turn_lease,
    )
    .await;
    bus.publish(&Subject::MemoryIngestWake, "")
        .await
        .expect("publish wake");

    let lease_deadline = Instant::now() + Duration::from_secs(3);
    while backend.count_turn(&turn_lease).await == 0 {
        assert!(
            Instant::now() < lease_deadline,
            "crashed lease was not reclaimed"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        backend.count_turn(&turn_lease).await,
        1,
        "crashed lease must be reclaimed exactly once"
    );

    token.cancel();
    task.await.expect("worker stops cleanly");
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_memory_ingest_recovers_on_nats_gap() {
    let fixture = IsolatedFixture::create().await;
    let (bus, server) = afd_bus::test_util::detached().expect("detached bus");
    let wake_sub = bus
        .subscribe(&Subject::MemoryIngestWake)
        .await
        .expect("subscribe");

    let backend = Arc::new(ScriptedBackend::new(0));
    let worker = IngestWorker::new(
        fixture.database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );

    let token = CancellationToken::new();
    let task = tokio::spawn(worker.run_with_wake(Some(wake_sub), token.clone()));
    tokio::time::sleep(Duration::from_millis(80)).await;

    // Enqueue with an unreachable bus so the NATS wake is dropped and no local Notify fires.
    let writer = Memories::new(fixture.database.clone(), Entropy::new())
        .with_bus(afd_bus::test_util::unreachable());
    let turn_gap = mint_id();
    writer
        .enqueue_turn(
            &fixture.workspace_id,
            &fixture.fleet_id,
            &scrubbed_turn(turn_gap.clone(), "recover via bus gap"),
            af_core::clock::now(),
        )
        .await
        .expect("enqueue dropped-wake turn");

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        backend.count_turn(&turn_gap).await,
        0,
        "worker must stay idle with 0 polling when wake is dropped"
    );

    server.gap(&Subject::MemoryIngestWake);
    let deadline = Instant::now() + Duration::from_secs(2);
    while backend.count_turn(&turn_gap).await == 0 {
        assert!(
            Instant::now() < deadline,
            "worker did not recover on Received::Gap"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    token.cancel();
    task.await.expect("worker stops cleanly");
    fixture.cleanup().await;
}
