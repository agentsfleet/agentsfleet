//! A turn settled while the memory model cannot be used: it waits in the
//! queue, recall still answers from Postgres, and it is saved afterwards,
//! however long the outage was.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::test_util::Capture as Metrics;
use afd_memory::backend::hybrid::PgHybridBackend;
use afd_memory::backend::{MemoryBackend as _, MemoryScope};
use jiff::Timestamp;
use tokio_util::sync::CancellationToken;

use crate::provider::{Account, backend, job, queued};
use crate::test_integration_hybrid::INGEST_QUEUE_LOCK;
use crate::workspace::{Grants, Workspace, delta};

/// Failures in a row, past the few a retry would absorb.
const FAILURES: i32 = 8;

/// Recall still answers, from Postgres, while the provider is left alone.
async fn recalls_from_postgres(
    ws: &Workspace,
    fleet: &Uuid7,
    backend: &Arc<PgHybridBackend>,
    now: Timestamp,
) {
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let visibility = af_wire::memory::Visibility::Fleet;
    let known = delta("deploy_window", "semantic", visibility);
    ws.memories
        .capture(fleet, &[known], now)
        .await
        .expect("a known fact");
    let recalled = backend
        .search(&scope, "deploy_window", 5, Duration::from_secs(2))
        .await
        .expect("recall answers from Postgres");
    assert!(
        recalled
            .iter()
            .any(|hit| hit.content.contains("deploy_window"))
    );
}

// Value: protects=nothing a fleet learned is lost while the memory account has
// no credit; fails_when=a refusal for quota spends a job's attempts and it is
// given up on, or recall stops answering; seam=the ingest worker over Postgres
// and a provider that refuses, then answers.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_turn_waits_out_an_empty_memory_account_and_is_then_saved() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("quota-owl", Grants::default()).await;
    let account = Arc::new(Account::default());
    let backend = backend(&ws, &account).await;
    let mut now = af_core::clock::now();
    // Queued a second apart, so the claim's order is theirs and not chance.
    let earlier = af_core::clock::before(now, Duration::from_secs(1));
    let (turn, worker) = queued(&ws, &fleet, &backend, earlier).await;
    let (behind, _) = queued(&ws, &fleet, &backend, now).await;
    let untouched = job(&ws, &behind).await.next_attempt_at;
    let metrics = Metrics::install();
    let failed = [("backend", "pg_hybrid"), ("outcome", "unavailable")];
    let before = metrics.histogram_count("agentsfleet.memory.ingest_ms", &failed);
    let refused = [
        ("operation", "ingest"),
        ("http_status_class", "4xx"),
        ("provider_code", "insufficient_quota"),
    ];
    let counted = metrics.sum("agentsfleet_memory_backend_degraded_total", &refused);

    for round in 0..FAILURES {
        assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
        assert!(job(&ws, &turn).await.waits_after(0));
        if round == 0 {
            let left = job(&ws, &behind).await.next_attempt_at;
            assert_eq!(left, untouched, "a held pass leaves the jobs behind alone");
        }
        now = af_core::clock::after(now, Duration::from_mins(6));
    }
    assert_eq!(
        metrics.histogram_count("agentsfleet.memory.ingest_ms", &failed),
        before + 1,
        "a call that was never sent is no failed save"
    );
    assert_eq!(
        metrics.sum("agentsfleet_memory_backend_degraded_total", &refused),
        counted + 1,
        "the worker counts the one refusal the provider gave"
    );
    recalls_from_postgres(&ws, &fleet, &backend, now).await;

    account.has_credit.store(true, Ordering::SeqCst);
    assert_eq!(worker.process_once(now).await.expect("a drain"), 2);
    assert!(job(&ws, &turn).await.saved);
    assert!(job(&ws, &behind).await.saved);
    ws.cleanup().await;
}

// Value: protects=an outage longer than a few retries loses no turn;
// fails_when=a job is given up on for having failed too often; seam=the ingest
// worker over Postgres and a provider that is down, then answers.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_turn_outlasts_a_long_provider_outage() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("outage-otter", Grants::default()).await;
    let account = Account::funded();
    account.is_down.store(true, Ordering::SeqCst);
    let backend = backend(&ws, &account).await;
    let mut now = af_core::clock::now();
    let (turn, worker) = queued(&ws, &fleet, &backend, now).await;
    let metrics = Metrics::install();
    let waiting = || metrics.gauge("agentsfleet_memory_unsaved_turns", &[]);
    let last = |tried| metrics.gauge(&format!("agentsfleet_memory_last_{tried}_seconds"), &[]);
    // The process keeps both times across tests, so each is read against itself.
    let saved_before = last("save");

    for failed in 1..=FAILURES {
        assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
        let waiting = job(&ws, &turn).await;
        assert!(waiting.waits_after(failed));
        let wait = af_core::clock::elapsed(now, waiting.next_attempt_at.to_jiff()).as_secs();
        let doubled = 1_u64 << failed;
        assert!(
            (doubled..doubled + 10).contains(&wait),
            "{failed}: {wait} s"
        );
        now = af_core::clock::after(now, Duration::from_hours(1));
    }
    // Counted by the pass itself, with no idle moment to wait for.
    let during = waiting().expect("the waiting turn is counted");
    assert!(during >= 1, "{during}");
    let failed_at = last("failed_save").expect("the failed tries are dated");
    let tried_at = u64::try_from(now.as_second()).expect("a time after 1970");
    assert!(
        failed_at + 3_600 >= tried_at,
        "the last failed try is the dated one"
    );
    assert_eq!(last("save"), saved_before, "nothing was saved meanwhile");

    account.is_down.store(false, Ordering::SeqCst);
    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
    let saved = job(&ws, &turn).await;
    assert!(saved.saved);
    assert_eq!(waiting(), Some(during - 1), "a saved turn waits no more");
    assert!(last("save") > Some(failed_at), "the newest try saved");
    assert_eq!(saved.attempt_count, FAILURES);
    ws.cleanup().await;
}

// Value: protects=an empty account costs one refused call per wait, however
// many turns are queued or arrive, and the turns that wait are counted;
// fails_when=the worker asks the provider again for the next turn, or its gauge
// stays empty; seam=the worker's own loop over Postgres.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_held_worker_asks_the_provider_once_however_many_turns_wait() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("held-heron", Grants::default()).await;
    let account = Arc::new(Account::default());
    let backend = backend(&ws, &account).await;
    let now = af_core::clock::now();
    // Queued a second apart, so the claim's order is theirs and not chance.
    let before = |seconds| af_core::clock::before(now, Duration::from_secs(seconds));
    let (first, worker) = queued(&ws, &fleet, &backend, before(2)).await;
    // Queueing the first left the worker one wake, which claims this one and
    // puts it back without a call.
    let (behind, _) = queued(&ws, &fleet, &backend, before(1)).await;
    let (last, _) = queued(&ws, &fleet, &backend, now).await;
    let untouched = job(&ws, &last).await.next_attempt_at;
    let metrics = Metrics::install();
    let stop = CancellationToken::new();
    let running = tokio::spawn(worker.run(stop.clone()));

    let put_back = af_core::clock::after(now, Duration::from_mins(4));
    let held = async {
        while job(&ws, &first).await.next_attempt_at.to_jiff() < put_back {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), held)
        .await
        .expect("the first turn is put back");
    // Long enough for a worker that went on asking to reach the next turn.
    tokio::time::sleep(Duration::from_millis(500)).await;
    stop.cancel();
    running.await.expect("the worker stops");

    assert_eq!(account.refused.load(Ordering::SeqCst), 1);
    assert!(job(&ws, &behind).await.waits_after(0));
    // A worker that did not sleep would have claimed this one too.
    assert_eq!(job(&ws, &last).await.next_attempt_at, untouched);
    let waiting = metrics.gauge("agentsfleet_memory_unsaved_turns", &[]);
    assert!(waiting.is_some_and(|turns| turns >= 1), "{waiting:?}");
    ws.cleanup().await;
}
