//! Shutdown-during-completion regression proof for [`IngestWorker`].

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use afd_db::test_util::mint_id;
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::{IngestWorker, Memories};
use async_trait::async_trait;
use sqlx::Connection as _;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::{AT, CountedFixture};
use crate::test_integration_hybrid::INGEST_QUEUE_LOCK;
use crate::test_integration_ingest_wake::scrubbed_turn;

#[derive(Debug)]
struct CancelDuringCompleteBackend {
    owner: Db,
    stop: CancellationToken,
    ingested: AtomicUsize,
}

async fn wait_for_blocked_completion(owner: &Db, blocker_pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let blocked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))",
        )
        .bind(blocker_pid)
        .fetch_one(&mut *owner.acquire().await.expect("observer"))
        .await
        .expect("check blocked completion");
        if blocked {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "complete_and_next never blocked on locked job row"
        );
        tokio::task::yield_now().await;
    }
}

#[async_trait]
impl MemoryBackend for CancelDuringCompleteBackend {
    fn name(&self) -> &'static str {
        "cancel_during_complete"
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
        let count = self.ingested.fetch_add(1, Ordering::SeqCst);
        if count == 0 {
            let turn_id = turn.turn_id().clone();
            let owner = self.owner.clone();
            let stop = self.stop.clone();
            let (locked_tx, locked_rx) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                let mut conn = owner.acquire().await.expect("blocker conn");
                let mut tx = conn.begin().await.expect("blocker tx");
                sqlx::query("SELECT id FROM memory.ingest_jobs WHERE turn_id = $1 FOR UPDATE")
                    .bind(&turn_id)
                    .fetch_one(&mut *tx)
                    .await
                    .expect("lock job row before complete_and_next");
                let blocker_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                    .fetch_one(&mut *tx)
                    .await
                    .expect("blocker pid");
                locked_tx.send(()).expect("signal lock acquired");
                wait_for_blocked_completion(&owner, blocker_pid).await;
                stop.cancel();
                tx.rollback().await.expect("release completion blocker");
            });
            locked_rx.await.expect("blocker acquired job row lock");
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

async fn job_counts(owner: &Db) -> (i64, i64, i64) {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_cancel_during_complete_releases_unused_next_claim() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let fixture = CountedFixture::create().await;
    let api = fixture.open_single_api_pool().await;
    let seeder = Memories::new(fixture.seed_api.clone(), Entropy::new());
    for i in 0..2 {
        let at = af_core::clock::after(AT, Duration::from_secs(i));
        seeder
            .enqueue_turn(
                &fixture.workspace_id,
                &fixture.reader_id,
                &scrubbed_turn(mint_id(), &format!("shutdown-race-{i}")),
                at,
            )
            .await
            .expect("enqueue turn");
    }

    let stop = CancellationToken::new();
    let backend = Arc::new(CancelDuringCompleteBackend {
        owner: fixture.owner.clone(),
        stop: stop.clone(),
        ingested: AtomicUsize::new(0),
    });
    let worker = IngestWorker::new(
        api.clone(),
        Arc::clone(&backend) as Arc<dyn MemoryBackend>,
        Arc::new(Notify::new()),
    );
    worker.run(stop).await;

    assert_eq!(backend.ingested.load(Ordering::SeqCst), 1);
    assert_eq!(
        job_counts(&fixture.owner).await,
        (1, 1, 0),
        "turn 2 claimed inside complete_and_next must be released when shutdown arrives mid-tx"
    );

    api.close().await;
    fixture.cleanup().await;
}
