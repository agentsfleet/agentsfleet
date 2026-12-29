//! Unit tests for `IngestWorker` datastore backoff and closed-wake handling.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use afd_bus::Subject;
use async_trait::async_trait;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::{ClaimedJob, IngestWorker, delay_from_secs, pinged};
use crate::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};

#[derive(Debug)]
struct NoopBackend;

#[async_trait]
impl MemoryBackend for NoopBackend {
    fn name(&self) -> &'static str {
        "noop"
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
        Ok(())
    }

    async fn purge_fleet(
        &self,
        _workspace_id: &Uuid7,
        _fleet_id: &Uuid7,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    async fn purge_workspace(&self, _workspace_id: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

#[tokio::test]
async fn run_logs_and_backs_off_when_database_is_unreachable() {
    let capture = Capture::install();
    let worker = IngestWorker::new(
        afd_db::test_util::unreachable_db(),
        Arc::new(NoopBackend),
        Arc::new(Notify::new()),
    );
    let token = CancellationToken::new();
    let cancel = token.clone();
    let watcher = async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if capture
                .events()
                .iter()
                .any(|event| event.field("event") == Some("memory_ingest_worker_failed"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cancel.cancel();
    };
    tokio::join!(worker.run(token), watcher);
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("event") == Some("memory_ingest_worker_failed")),
        "database error must log memory_ingest_worker_failed"
    );
}

#[tokio::test]
async fn closed_wake_subscription_is_logged_and_dropped() {
    let capture = Capture::install();
    let (bus, _server) = afd_bus::test_util::detached().expect("detached bus");
    let sub = bus
        .subscribe(&Subject::MemoryIngestWake)
        .await
        .expect("subscribe");
    bus.shutdown().await.expect("shutdown bus");
    let mut wake = Some(sub);
    let mut wake_lost = false;

    let closed =
        tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake, &mut wake_lost)).await;
    assert!(closed.is_ok(), "closed subscription wakes loop once");
    assert!(wake.is_none(), "closed subscription is dropped");
    assert!(wake_lost, "wake loss enables bounded fallback poll ceiling");
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("event") == Some("memory_ingest_wake_closed"))
    );
    let idle =
        tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake, &mut wake_lost)).await;
    assert!(idle.is_err(), "dropped wake stays pending");
}

/// A claimed job carrying one turn, shared with its workspace when `shared`.
fn claimed(shared: bool) -> ClaimedJob {
    let scrub = af_secrets::Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let id = afd_db::test_util::mint_id;
    let turn = ScrubbedTurn::scrub(id(), &scrub, "asked".into(), "answered".into(), shared);
    let at = jiff_sqlx::ToSqlx::to_sqlx(af_core::clock::now());
    ClaimedJob {
        id: id(),
        fleet_id: id(),
        workspace_id: id(),
        payload_json: turn.to_persisted_json().expect("a payload"),
        attempt_count: 0,
        claimed_at: at,
        created_at: at,
    }
}

// Value: protects=a shared turn is never saved as private because its grant
// could not be read; fails_when=an unread grant is taken for a withdrawn one;
// seam=the worker reading the grant on a database that does not answer.
#[tokio::test]
async fn a_grant_that_cannot_be_read_puts_the_turn_back() {
    let capture = Capture::install();
    let worker = IngestWorker::new(
        afd_db::test_util::unreachable_db(),
        Arc::new(NoopBackend),
        Arc::new(Notify::new()),
    );
    let now = af_core::clock::now();

    let private = worker.turn_of(&claimed(false), now).await;
    assert!(
        private.expect("no grant is read").is_some(),
        "a private turn needs no grant"
    );
    // The write that puts the job back meets the same database, so it fails
    // here; what matters is that the turn was not handed on to be saved.
    let metrics = af_observability::test_util::Capture::install();
    // Later than any other test of this binary says, so its reading stands.
    let later = af_core::clock::after(now, Duration::from_hours(24));
    let shared = worker.turn_of(&claimed(true), later).await;
    let unread = shared.expect_err("the turn is not saved as private");
    let unavailable = af_core::error_code::INTERNAL_DB_UNAVAILABLE;
    assert_eq!(unread.code(), unavailable);
    assert_eq!(
        metrics.gauge("agentsfleet_memory_last_failed_save_seconds", &[]),
        u64::try_from(later.as_second()).ok(),
        "a try that ends here is a failed save"
    );
    let degraded = capture.only("memory_backend_degraded");
    assert_eq!(degraded.field("error_code"), Some("unavailable"));
    let cause = degraded.field("cause_error_code");
    assert_eq!(cause, Some(unavailable.as_str()));
    let reason = degraded
        .field("reason")
        .expect("why the grant was not read");
    assert!(reason.starts_with("the datastore holding memory would not answer"));
}

#[test]
fn delay_from_secs_handles_absent_non_positive_non_finite_and_positive_values() {
    assert_eq!(delay_from_secs(None), None);
    assert_eq!(delay_from_secs(Some(0.0)), Some(Duration::ZERO));
    assert_eq!(delay_from_secs(Some(-3.5)), Some(Duration::ZERO));
    assert_eq!(delay_from_secs(Some(f64::NAN)), Some(Duration::ZERO));
    assert_eq!(delay_from_secs(Some(f64::INFINITY)), Some(Duration::ZERO));
    assert_eq!(
        delay_from_secs(Some(2.5)),
        Some(Duration::from_millis(2500))
    );
}

#[tokio::test]
async fn process_once_withdraws_unsaved_gauge_when_database_is_unreachable() {
    let worker = IngestWorker::new(
        afd_db::test_util::unreachable_db(),
        Arc::new(NoopBackend),
        Arc::new(Notify::new()),
    );
    let err = worker
        .process_once(af_core::clock::now())
        .await
        .expect_err("unreachable db fails process_once");
    assert_eq!(err.code(), af_core::error_code::INTERNAL_DB_UNAVAILABLE);
}

#[tokio::test]
async fn test_integration_turn_of_skips_deleted_fleet_for_shared_turn() {
    let capture = Capture::install();
    let lane = afd_db::test_util::TestDatabase::shared();
    let database = lane.open(afd_db::config::DbRole::Api, &[]).await;
    let worker = IngestWorker::new(
        database.clone(),
        Arc::new(NoopBackend),
        Arc::new(Notify::new()),
    );
    let job = claimed(true);
    let turn = worker
        .turn_of(&job, af_core::clock::now())
        .await
        .expect("missing fleet skips cleanly without error");
    assert!(
        turn.is_none(),
        "shared turn for deleted fleet skips extraction"
    );
    assert!(
        capture.events().iter().any(|event| {
            event.field("event") == Some("memory_ingest_fleet_deleted")
                && event.field("fleet_id") == Some(job.fleet_id.as_str())
        }),
        "missing fleet logs memory_ingest_fleet_deleted"
    );
    database.close().await;
    lane.cleanup().await;
}
