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

use super::{IngestWorker, pinged};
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
