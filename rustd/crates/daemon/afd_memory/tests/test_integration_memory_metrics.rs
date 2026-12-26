//! Live Postgres proof that `Memories::recall` and `IngestWorker::process_once`
//! emit `agentsfleet.memory.search_ms` and `agentsfleet.memory.ingest_ms` on both
//! `Ok` and `Err` outcomes.
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_observability::metrics::declared::memory as declared_memory;
use af_observability::metrics::label::memory::{MemoryBackendKind, MemoryOpOutcome};
use af_observability::semconv;
use af_observability::test_util::Capture;
use af_secrets::Scrub;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use async_trait::async_trait;
use jiff::Timestamp;
use tokio::sync::Notify;

const NOW: Timestamp = Timestamp::constant(1_765_000_000, 0);

#[derive(Debug, Default)]
struct ToggleMemoryBackend {
    fail_search: AtomicBool,
    fail_ingest: AtomicBool,
}

#[async_trait]
impl MemoryBackend for ToggleMemoryBackend {
    fn name(&self) -> &'static str {
        "pg_hybrid"
    }

    async fn search(
        &self,
        _scope: &MemoryScope,
        _query: &str,
        _limit: usize,
        _timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        if self.fail_search.load(Ordering::SeqCst) {
            return Err(BackendError::Timeout);
        }
        Ok(vec![MemoryHit {
            id: "hit-1".to_owned(),
            content: "staging deploys to eu-west".to_owned(),
            score: 0.9,
            writer_fleet_id: None,
            shared: false,
        }])
    }

    async fn ingest_turn(
        &self,
        _scope: &MemoryScope,
        _turn: &ScrubbedTurn,
        _timeout: Duration,
    ) -> Result<(), BackendError> {
        if self.fail_ingest.load(Ordering::SeqCst) {
            return Err(BackendError::Unavailable("simulated outage".to_owned()));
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

async fn seed_fleet() -> (TestDatabase, afd_db::Db, afd_db::Db, Uuid7, Uuid7) {
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");
    let (tenant, workspace, fleet) = (mint_id(), mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    FleetSeed::new(&fleet, &workspace, &tenant, "active")
        .insert(&mut *conn)
        .await
        .expect("fleet");
    drop(conn);
    let database = lane.open(DbRole::Api, &[]).await;
    (lane, owner, database, workspace, fleet)
}

fn labels(outcome: MemoryOpOutcome) -> [(&'static str, &'static str); 2] {
    [
        (semconv::LABEL_BACKEND, MemoryBackendKind::PgHybrid.as_str()),
        (semconv::LABEL_OUTCOME, outcome.as_str()),
    ]
}

fn sample_turn() -> ScrubbedTurn {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Staging moved to eu-west".to_owned(),
        "Noted eu-west".to_owned(),
        false,
    )
}

async fn exercise_recall_and_ingest(
    memories: &Memories,
    worker: &IngestWorker,
    backend: &ToggleMemoryBackend,
    workspace: &Uuid7,
    fleet: &Uuid7,
) {
    let _ = memories
        .recall(fleet, "staging", 5)
        .await
        .expect("ok recall");
    backend.fail_search.store(true, Ordering::SeqCst);
    let _ = memories
        .recall(fleet, "staging", 5)
        .await
        .expect("degraded recall");

    memories
        .enqueue_turn(workspace, fleet, &sample_turn(), NOW)
        .await
        .expect("enqueue ok");
    assert_eq!(worker.process_once(NOW).await.expect("ingest ok"), 1);
    backend.fail_ingest.store(true, Ordering::SeqCst);
    memories
        .enqueue_turn(workspace, fleet, &sample_turn(), NOW)
        .await
        .expect("enqueue fail");
    assert_eq!(worker.process_once(NOW).await.expect("ingest err"), 1);
}

#[tokio::test]
async fn test_integration_recall_and_ingest_emit_latency_histograms() {
    let _guard = crate::test_integration_hybrid::INGEST_QUEUE_LOCK
        .lock()
        .await;
    let capture = Capture::install();
    let backend = Arc::new(ToggleMemoryBackend::default());
    let (lane, owner, database, workspace, fleet) = seed_fleet().await;
    let memories = Memories::new(database.clone(), Entropy::new()).with_backend(
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Duration::from_secs(2),
    );
    let worker = IngestWorker::new(
        database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );

    let search = declared_memory::MEMORY_SEARCH_MS.wire_name();
    let ingest = declared_memory::MEMORY_INGEST_MS.wire_name();
    let before = (
        capture.histogram_count(search, &labels(MemoryOpOutcome::Ok)),
        capture.histogram_count(search, &labels(MemoryOpOutcome::Timeout)),
        capture.histogram_count(ingest, &labels(MemoryOpOutcome::Ok)),
        capture.histogram_count(ingest, &labels(MemoryOpOutcome::Unavailable)),
    );

    exercise_recall_and_ingest(&memories, &worker, &backend, &workspace, &fleet).await;

    assert!(capture.histogram_count(search, &labels(MemoryOpOutcome::Ok)) > before.0);
    assert!(capture.histogram_count(search, &labels(MemoryOpOutcome::Timeout)) > before.1);
    assert!(capture.histogram_count(ingest, &labels(MemoryOpOutcome::Ok)) > before.2);
    assert!(capture.histogram_count(ingest, &labels(MemoryOpOutcome::Unavailable)) > before.3);
    drop((memories, worker));
    database.close().await;
    owner.close().await;
    lane.cleanup().await;
}
