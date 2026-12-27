//! Live Postgres coverage for concurrent fleet-delete FK race immunity and
//! full-batch worker draining.
#![expect(
    clippy::expect_used,
    reason = "integration tests fail loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_secrets::Scrub;
use afd_db::test_util::{FleetSeed, mint_id};
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, PgHybridBackend, StaticKeySource,
};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use async_trait::async_trait;
use jiff::Timestamp;
use tokio::sync::{Barrier, Notify};
use tokio_util::sync::CancellationToken;

use crate::test_integration_hybrid::{INGEST_QUEUE_LOCK, start_stub};
use crate::test_integration_ingest_wake::{IsolatedFixture, scrubbed_turn};

const AT: Timestamp = Timestamp::constant(1_765_000_000, 0);

fn spawn_delete_on_barrier(
    db: afd_db::Db,
    fleet: Uuid7,
    barrier: Arc<Barrier>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        barrier.wait().await;
        sqlx::query("DELETE FROM fleet.fleets WHERE id = $1")
            .bind(&fleet)
            .execute(&mut *db.acquire().await.expect("del conn"))
            .await
            .expect("delete fleet");
    })
}

async fn seed_ephemeral_fleet(fixture: &IsolatedFixture, tenant: &Uuid7, name: &str) -> Uuid7 {
    let fleet = mint_id();
    FleetSeed::new(&fleet, &fixture.workspace_id, tenant, "active")
        .name(name)
        .insert(&mut *fixture.database.acquire().await.expect("api conn"))
        .await
        .expect("seed ephemeral fleet");
    fleet
}

async fn race_enqueue_deletes(fixture: &IsolatedFixture, tenant: &Uuid7, scrub: &Scrub) {
    let memories = Memories::new(fixture.database.clone(), Entropy::new());
    let dead_turn = ScrubbedTurn::scrub(mint_id(), scrub, "u".into(), "a".into(), false);
    let enqueued = memories
        .enqueue_turn(&fixture.workspace_id, &mint_id(), &dead_turn, AT)
        .await
        .expect("enqueue on missing fleet must not raise FK error");
    assert!(!enqueued);

    for i in 0..16 {
        let fleet = seed_ephemeral_fleet(fixture, tenant, &format!("fk-race-enq-{i}")).await;
        let barrier = Arc::new(Barrier::new(2));
        let del = spawn_delete_on_barrier(
            fixture.database.clone(),
            fleet.clone(),
            Arc::clone(&barrier),
        );
        let (mem, ws_id) = (memories.clone(), fixture.workspace_id.clone());
        let turn = ScrubbedTurn::scrub(mint_id(), scrub, "u".into(), "a".into(), false);
        let enq = tokio::spawn(async move {
            barrier.wait().await;
            mem.enqueue_turn(&ws_id, &fleet, &turn, AT).await
        });
        del.await.expect("delete join");
        enq.await
            .expect("enqueue join")
            .expect("concurrent delete + enqueue must never fail with FK violation");
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "loopback test client reaches only local stub"
)]
fn stub_hybrid_backend(database: afd_db::Db, base_url: String) -> Arc<PgHybridBackend> {
    Arc::new(PgHybridBackend::new(
        database,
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
        Arc::new(StaticKeySource::some(SecretString::new(
            "test-key".to_owned(),
        ))),
    ))
}

async fn race_mutation_deletes(fixture: &IsolatedFixture, tenant: &Uuid7, scrub: &Scrub) {
    let (base_url, _state, _handle) = start_stub().await;
    let backend = stub_hybrid_backend(fixture.database.clone(), base_url);
    for i in 0..5 {
        let fleet = seed_ephemeral_fleet(fixture, tenant, &format!("fk-race-mut-{i}")).await;
        let barrier = Arc::new(Barrier::new(2));
        let del = spawn_delete_on_barrier(
            fixture.database.clone(),
            fleet.clone(),
            Arc::clone(&barrier),
        );
        let backend_c = Arc::clone(&backend);
        let scope = MemoryScope {
            workspace_id: fixture.workspace_id.clone(),
            fleet_id: fleet,
            include_shared: false,
        };
        let turn = ScrubbedTurn::scrub(
            mint_id(),
            scrub,
            "Staging runs in eu-west.".into(),
            "Noted.".into(),
            false,
        );
        let write = tokio::spawn(async move {
            barrier.wait().await;
            backend_c
                .ingest_turn(&scope, &turn, Duration::from_secs(5))
                .await
        });
        del.await.expect("delete join");
        write
            .await
            .expect("ingest join")
            .expect("concurrent delete + apply_mutations must never fail with FK violation");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_concurrent_fleet_delete_causes_zero_fk_errors() {
    let fixture = IsolatedFixture::create().await;
    let tenant: Uuid7 =
        sqlx::query_scalar("SELECT tenant_id FROM identity.workspaces WHERE id = $1")
            .bind(&fixture.workspace_id)
            .fetch_one(&mut *fixture.database.acquire().await.expect("api conn"))
            .await
            .expect("workspace tenant");
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("scrub");
    race_enqueue_deletes(&fixture, &tenant, &scrub).await;
    race_mutation_deletes(&fixture, &tenant, &scrub).await;
    fixture.cleanup().await;
}

#[derive(Debug)]
struct CountingBackend {
    processed: AtomicUsize,
    cancel_on_first: Option<CancellationToken>,
}

#[async_trait]
impl MemoryBackend for CountingBackend {
    fn name(&self) -> &'static str {
        "counting"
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
        self.processed.fetch_add(1, Ordering::SeqCst);
        if let Some(token) = &self.cancel_on_first {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_worker_drains_over_batch_limit() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let fixture = IsolatedFixture::create().await;
    let memories = Memories::new(fixture.database.clone(), Entropy::new());
    let now = af_core::clock::now();
    // 9 turns exceeds BATCH_LIMIT (8) so the worker loops immediately for the second pass.
    for i in 0..9 {
        memories
            .enqueue_turn(
                &fixture.workspace_id,
                &fixture.fleet_id,
                &scrubbed_turn(mint_id(), &format!("batch turn {i}")),
                now,
            )
            .await
            .expect("enqueue batch turn");
    }

    let backend = Arc::new(CountingBackend {
        processed: AtomicUsize::new(0),
        cancel_on_first: None,
    });
    let worker = IngestWorker::new(
        fixture.database.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );
    let token = CancellationToken::new();
    let task = tokio::spawn(worker.run(token.clone()));

    let deadline = Instant::now() + Duration::from_secs(5);
    while backend.processed.load(Ordering::SeqCst) < 9 {
        assert!(Instant::now() < deadline, "full batch did not drain");
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    token.cancel();
    task.await.expect("worker stopped cleanly");
    assert_eq!(backend.processed.load(Ordering::SeqCst), 9);
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_worker_stops_on_mid_drain_cancel() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let fixture = IsolatedFixture::create().await;
    let memories = Memories::new(fixture.database.clone(), Entropy::new());
    memories
        .enqueue_turn(
            &fixture.workspace_id,
            &fixture.fleet_id,
            &scrubbed_turn(mint_id(), "mid-drain cancel"),
            af_core::clock::now(),
        )
        .await
        .expect("enqueue cancel turn");
    let cancel_token = CancellationToken::new();
    let cancelling = Arc::new(CountingBackend {
        processed: AtomicUsize::new(0),
        cancel_on_first: Some(cancel_token.clone()),
    });
    let cancel_worker = IngestWorker::new(
        fixture.database.clone(),
        Arc::clone(&cancelling) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );
    cancel_worker.run(cancel_token).await;
    assert_eq!(cancelling.processed.load(Ordering::SeqCst), 1);
    fixture.cleanup().await;
}
