//! How long a claimed turn is one worker's alone: past every provider call its
//! backend may make, however slow, and no longer than a worker that died needs.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::clock::after;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::test_util::mint_id;
use afd_memory::backend::{
    BackendError, INGEST_CALLS, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn,
};
use afd_memory::{IngestWorker, Memories};
use async_trait::async_trait;
use tokio::sync::Notify;

use crate::provider::{Account, backend, job, queued};
use crate::test_integration_hybrid::INGEST_QUEUE_LOCK;
use crate::test_integration_ingest_wake::{IsolatedFixture, scrubbed_turn};
use crate::workspace::{Grants, Workspace};

/// A provider that keeps the first turn it is asked about until it is let go,
/// and answers any later one at once.
#[derive(Debug, Default)]
struct SlowBackend {
    turns: AtomicUsize,
    asked: Notify,
    release: Notify,
}

#[async_trait]
impl MemoryBackend for SlowBackend {
    fn name(&self) -> &'static str {
        "slow"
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
        if self.turns.fetch_add(1, Ordering::SeqCst) == 0 {
            self.asked.notify_one();
            self.release.notified().await;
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

/// One queued turn, one worker whose provider has not answered, and a second
/// replica that looks for work at each of `looks`; how many turns it took.
async fn taken_by_a_second_replica(timeout: Option<Duration>, looks: &[Duration]) -> Vec<usize> {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let fixture = IsolatedFixture::create().await;
    let slow = Arc::new(SlowBackend::default());
    let replica = || {
        let worker = IngestWorker::new(
            fixture.database.clone(),
            Arc::clone(&slow) as Arc<dyn MemoryBackend>,
            Arc::new(Notify::new()),
        );
        match timeout {
            Some(timeout) => worker.with_timeout(timeout),
            None => worker,
        }
    };
    let queued_at = af_core::clock::now();
    Memories::new(fixture.database.clone(), Entropy::new())
        .enqueue_turn(
            &fixture.workspace_id,
            &fixture.fleet_id,
            &scrubbed_turn(mint_id(), "Staging runs in eu-west."),
            queued_at,
        )
        .await
        .expect("the turn queues");

    let first = replica();
    let working = tokio::spawn(async move { first.process_once(queued_at).await });
    slow.asked.notified().await;
    let second = replica();
    let mut taken = Vec::new();
    for look in looks {
        let found = second.process_once(after(queued_at, *look)).await;
        taken.push(found.expect("the second replica looks"));
    }
    let metrics = af_observability::test_util::Capture::install();
    let saved_at = || metrics.gauge("agentsfleet_memory_last_save_seconds", &[]);
    let second_saved = saved_at();
    slow.release.notify_one();
    working
        .await
        .expect("the first worker ends")
        .expect("its write is fenced, not failed");
    assert_eq!(saved_at(), second_saved, "the first replica lost its claim");
    fixture.cleanup().await;
    taken
}

// Value: protects=one turn is paid for once, however slow the provider;
// fails_when=the hold ends before three calls at their full time could, or a
// dead worker's turn is never taken again; seam=two workers over one queue row.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_claim_outlives_three_slow_calls_and_then_ends() {
    let taken = taken_by_a_second_replica(
        None,
        &[
            Duration::from_secs(61),
            Duration::from_mins(6),
            Duration::from_secs(7 * 60 + 1),
        ],
    )
    .await;
    assert_eq!(taken, [0, 0, 1], "three calls of two minutes, and a margin");
}

// Value: protects=raising the time of one call raises the hold with it;
// fails_when=the hold is a number of its own; seam=as above.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_claim_follows_the_configured_call_time() {
    let taken = taken_by_a_second_replica(
        Some(Duration::from_mins(10)),
        &[Duration::from_mins(30), Duration::from_secs(31 * 60 + 1)],
    )
    .await;
    assert_eq!(taken, [0, 1]);
}

// Value: protects=the hold counts every call the backend makes; fails_when=an
// extraction gains a provider call and the hold is not told; seam=the provider's
// own count over one saved turn.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_turn_that_teaches_a_fact_makes_every_call_the_hold_counts() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("three-calls", Grants::default()).await;
    let account = Account::funded();
    let backend = backend(&ws, &account).await;
    let now = af_core::clock::now();
    let (turn, worker) = queued(&ws, &fleet, &backend, now).await;

    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);

    assert!(job(&ws, &turn).await.saved);
    let calls = account.calls.load(Ordering::SeqCst);
    assert_eq!(u32::try_from(calls), Ok(INGEST_CALLS));
    ws.cleanup().await;
}
