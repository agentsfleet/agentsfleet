//! Dimension 3.1 (`M270_001`): an idle `agentsfleetd` replica executes 0 background
//! Postgres queries over 10 seconds across EVERY task in `BACKGROUND_TASKS` (even with
//! OTLP export active) and carries no `billing_settler`.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration proof fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::env::MapEnv;
use af_core::id::Uuid7;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_memory::IngestWorker;
use agentsfleetd::inventory::{
    CHECKPOINT_MAINTENANCE, MEMORY_INGEST, OTLP_EXPORT, OUTBOUND_WORKER, TIMER_DISPATCHER,
};
use agentsfleetd::serve::boot;
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use async_trait::async_trait;
use axum::Json;
use axum::routing::post;
use tokio::sync::Notify;

const GOOD_KEK: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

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

    async fn purge_fleet(&self, _ws: &Uuid7, _fleet: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }

    async fn purge_workspace(&self, _ws: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

async fn mock_otlp_collector() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind collector");
    let endpoint = format!("http://{}", listener.local_addr().expect("collector addr"));
    let handle = tokio::spawn(async move {
        let router = axum::Router::new().route(
            "/v1/{signal}",
            post(async || Json(serde_json::json!({}))),
        );
        axum::serve(listener, router)
            .await
            .expect("mock collector serves until aborted");
    });
    (endpoint, handle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_idle_daemon_zero_background_queries() {
    install_subscriber();
    let (database, owner) = counted_database().await;
    let (otlp_endpoint, collector) = mock_otlp_collector().await;
    let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
    let api_url = database.api_url();
    let pairs: Vec<_> = [
        ("DATABASE_URL_API", api_url.as_str()),
        ("NATS_URL", nats.as_str()),
        ("ENCRYPTION_MASTER_KEY", GOOD_KEK),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", otlp_endpoint.as_str()),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json"),
        ("OTEL_EXPORTER_OTLP_TIMEOUT", "1000"),
    ]
    .into_iter()
    .chain(agentsfleetd::test_util::SESSION_PEPPER)
    .chain(agentsfleetd::test_util::IDENTITY)
    .chain(agentsfleetd::test_util::runner_stream::environment())
    .collect();
    let env = MapEnv::from_pairs(pairs);

    let mut supervisor = Supervisor::new();
    let booted = boot(&env, 0, &mut supervisor)
        .await
        .expect("idle daemon boots on counted Postgres 19");

    // Also run `memory:ingest` on the same API-role pool so ALL idle background workers
    // are active simultaneously during the 10-second zero-query window.
    let memory_db = database.open(DbRole::Api, &[]).await;
    let memory_wake = booted
        .bus
        .subscribe(&afd_bus::Subject::MemoryIngestWake)
        .await
        .expect("subscribe memory ingest wake");
    let ingest_worker = IngestWorker::new(
        memory_db.clone(),
        Arc::new(NoopBackend),
        Arc::new(Notify::new()),
    );
    supervisor.spawn(MEMORY_INGEST, move |token| {
        ingest_worker.run_with_wake(Some(memory_wake), token)
    });

    let inventory = supervisor.inventory();
    assert!(
        !inventory.contains(&"billing_settler"),
        "billing_settler must be deleted from BACKGROUND_TASKS: {inventory:?}"
    );
    for required in [
        OUTBOUND_WORKER,
        TIMER_DISPATCHER,
        CHECKPOINT_MAINTENANCE,
        MEMORY_INGEST,
        OTLP_EXPORT,
    ] {
        assert!(
            inventory.contains(&required),
            "expected {required} in supervised inventory: {inventory:?}"
        );
    }

    // Let boot-time initial scans settle into their idle `select!` loops.
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let window = Window::open(&owner).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let ran = window.close().await;

    let report = supervisor.shutdown().await;
    assert!(report.is_clean(), "clean daemon shutdown: {report:?}");
    collector.abort();
    memory_db.close().await;
    drop(booted);
    owner.close().await;
    database.cleanup().await;

    assert_eq!(
        ran.total(),
        0,
        "idle daemon executed {} SQL statements over 10s: {:?}",
        ran.total(),
        ran.statements()
    );
}
