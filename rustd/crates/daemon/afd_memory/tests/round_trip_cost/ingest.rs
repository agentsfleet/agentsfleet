//! Round-trip cost and non-stranding proofs for [`IngestWorker`].

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{Window, transactions_begun};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use async_trait::async_trait;
use jiff::Timestamp;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{AT, CountedFixture, assert_no_prepared_set_local, prepared_statements};
use crate::test_integration_hybrid::INGEST_QUEUE_LOCK;
use crate::test_integration_ingest_wake::scrubbed_turn;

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

struct ProcessOnceExpect {
    processed: usize,
    acquires: u64,
    job_calls: Option<u64>,
}

impl ProcessOnceExpect {
    const fn new(processed: usize, acquires: u64, job_calls: Option<u64>) -> Self {
        Self {
            processed,
            acquires,
            job_calls,
        }
    }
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

async fn wait_for_acquires(api: &Db, baseline: u64, delta: u64, context: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while api.acquires() < baseline + delta {
        assert!(Instant::now() < deadline, "{context}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn boot_live_worker(
    api: &Db,
    backend: &Arc<CountingBackend>,
) -> (Arc<Notify>, CancellationToken, JoinHandle<()>) {
    let wake = Arc::new(Notify::new());
    let live_worker = IngestWorker::new(
        api.clone(),
        Arc::clone(backend) as Arc<dyn MemoryBackend>,
        Arc::clone(&wake),
    );
    let token = CancellationToken::new();
    let before_boot = api.acquires();
    let task = tokio::spawn(live_worker.run_with_wake(None, token.clone()));
    wait_for_acquires(api, before_boot, 1, "initial idle pass ran").await;
    tokio::time::sleep(Duration::from_millis(40)).await;
    (wake, token, task)
}

async fn assert_live_wake_costs(
    fixture: &CountedFixture,
    api: &Db,
    backend: &Arc<CountingBackend>,
) {
    let (wake, token, task) = boot_live_worker(api, backend).await;

    let acq_empty = api.acquires();
    let begun_empty = transactions_begun(&fixture.owner).await;
    wake.notify_one();
    wait_for_acquires(api, acq_empty, 1, "empty wake did not run").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(api.acquires() - acq_empty, 1, "empty wake uses 1 acquire");
    assert_eq!(transactions_begun(&fixture.owner).await - begun_empty, 1);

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
    wait_for_acquires(api, acq_one, 2, "completion tx did not finish").await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(api.acquires() - acq_one, 2, "1-turn wake uses 2 acquires");
    assert_eq!(transactions_begun(&fixture.owner).await - begun_one, 2);
    assert_no_prepared_set_local(&prepared_statements(api).await);

    token.cancel();
    task.await.expect("worker stopped cleanly");
}

async fn assert_process_once_cost(
    fixture: &CountedFixture,
    api: &Db,
    worker: &IngestWorker,
    run_at: Timestamp,
    expected: ProcessOnceExpect,
) {
    let acq = api.acquires();
    let begun = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    assert_eq!(
        worker.process_once(run_at).await.expect("process_once"),
        expected.processed
    );
    let obs = window.close().await;
    assert_eq!(api.acquires() - acq, expected.acquires);
    assert_eq!(
        transactions_begun(&fixture.owner).await - begun,
        expected.acquires
    );
    if let Some(expected_calls) = expected.job_calls {
        assert_eq!(
            obs.calls_containing("memory.ingest_jobs"),
            expected_calls,
            "memory.ingest_jobs calls: {:?}",
            obs.statements()
        );
        assert_no_prepared_set_local(&prepared_statements(api).await);
    }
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

    let expect_empty = ProcessOnceExpect::new(0, 1, Some(2));
    assert_process_once_cost(&fixture, &api, &worker, run_at, expect_empty).await;

    enqueue_turns(&fixture, 1, "single").await;
    let expect_single = ProcessOnceExpect::new(1, 2, Some(4));
    assert_process_once_cost(&fixture, &api, &worker, run_at, expect_single).await;

    enqueue_turns(&fixture, 2, "pair").await;
    let expect_pair = ProcessOnceExpect::new(2, 3, None);
    assert_process_once_cost(&fixture, &api, &worker, run_at, expect_pair).await;

    assert_live_wake_costs(&fixture, &api, &backend).await;

    api.close().await;
    fixture.cleanup().await;
}

async fn ingest_job_counts(owner: &Db) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT count(*) FILTER (WHERE completed_at IS NOT NULL), \
                count(*) FILTER (WHERE completed_at IS NULL AND claimed_at IS NULL), \
                count(*) FILTER (WHERE completed_at IS NULL AND claimed_at IS NOT NULL) \
           FROM memory.ingest_jobs",
    )
    .fetch_one(&mut *owner.acquire().await.expect("owner conn"))
    .await
    .expect("job counts")
}

async fn assert_batch_limit_leaves_overflow_unclaimed(
    fixture: &CountedFixture,
    api: &Db,
    run_at: Timestamp,
) {
    enqueue_turns(fixture, 9, "batch").await;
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
    let (completed, unclaimed_pending, _) = ingest_job_counts(&fixture.owner).await;
    assert_eq!((completed, unclaimed_pending), (8, 1));
    assert_eq!(
        worker.process_once(run_at).await.expect("remaining turn"),
        1
    );
}

async fn assert_cancel_mid_drain_leaves_next_unclaimed(fixture: &CountedFixture, api: &Db) {
    enqueue_turns(fixture, 2, "cancel").await;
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

    assert_eq!(
        ingest_job_counts(&fixture.owner).await,
        (10, 1, 0),
        "turn 2 must never be claimed or stranded when cancelled during turn 1"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_ingest_worker_never_strands_job_on_batch_limit_or_cancel() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let fixture = CountedFixture::create().await;
    let api = fixture.open_single_api_pool().await;
    let run_at = af_core::clock::after(AT, Duration::from_secs(60));

    assert_batch_limit_leaves_overflow_unclaimed(&fixture, &api, run_at).await;
    assert_cancel_mid_drain_leaves_next_unclaimed(&fixture, &api).await;

    api.close().await;
    fixture.cleanup().await;
}
