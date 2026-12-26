//! An idle `agentsfleetd` replica executes 0 background Postgres queries over
//! 10 seconds across EVERY task in `BACKGROUND_TASKS` (even with OTLP export
//! active) and carries no async billing settler task.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration proof fails loudly on unmet preconditions"
)]

use std::time::Duration;

use af_core::env::MapEnv;
use afd_db::test_util::statements::{Window, counted_database};
use agentsfleetd::inventory::{
    CHECKPOINT_MAINTENANCE, MEMORY_INGEST, OTLP_EXPORT, OUTBOUND_WORKER, TIMER_DISPATCHER,
};
use agentsfleetd::serve::boot;
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use axum::Json;
use axum::routing::post;

const GOOD_KEK: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Terminal idle-probe SQL fragments from all four DB-backed background workers
/// (outbound delivery, timer dispatcher, checkpoint maintenance, memory ingest).
const BOOT_IDLE_PROBE_MARKERS: [&str; 4] = [
    "min(claim_expires_at)",
    "MIN(fire_at)",
    "runner.checkpoint_purges",
    "GREATEST(next_attempt_at",
];

async fn mock_otlp_collector() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind collector");
    let endpoint = format!("http://{}", listener.local_addr().expect("collector addr"));
    let handle = tokio::spawn(async move {
        let router =
            axum::Router::new().route("/v1/{signal}", post(async || Json(serde_json::json!({}))));
        axum::serve(listener, router)
            .await
            .expect("mock collector serves until aborted");
    });
    (endpoint, handle)
}

fn idle_daemon_env(api_url: &str, nats: &str, otlp_endpoint: &str) -> MapEnv {
    let pairs: Vec<_> = [
        ("DATABASE_URL_API", api_url),
        ("NATS_URL", nats),
        ("ENCRYPTION_MASTER_KEY", GOOD_KEK),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", otlp_endpoint),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json"),
        ("OTEL_EXPORTER_OTLP_TIMEOUT", "1000"),
    ]
    .into_iter()
    .chain(agentsfleetd::test_util::IDENTITY)
    .chain(agentsfleetd::test_util::runner_stream::environment())
    .collect();
    MapEnv::from_pairs(pairs)
}

fn assert_supervised_inventory(inventory: &[&str]) {
    assert!(
        inventory.iter().all(|name| !name.starts_with("billing")),
        "no background billing settler task may remain in BACKGROUND_TASKS: {inventory:?}"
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
}

async fn wait_for_boot_idle_probes(boot_window: &Window) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let snap = boot_window.snapshot().await;
        if BOOT_IDLE_PROBE_MARKERS
            .iter()
            .all(|marker| snap.calls_containing(marker) > 0)
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "background workers did not finish initial idle probes within 15s: {:?}",
            snap.statements()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_idle_daemon_zero_background_queries() {
    install_subscriber();
    let (database, owner) = counted_database().await;
    let boot_window = Window::open(&owner).await;
    let (otlp_endpoint, collector) = mock_otlp_collector().await;
    let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
    let api_url = database.api_url();
    let env = idle_daemon_env(&api_url, &nats, &otlp_endpoint);

    let mut supervisor = Supervisor::new();
    let booted = boot(&env, 0, &mut supervisor)
        .await
        .expect("idle daemon boots on counted Postgres 19");
    assert_supervised_inventory(&supervisor.inventory());

    wait_for_boot_idle_probes(&boot_window).await;
    drop(boot_window);
    let window = Window::open(&owner).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let ran = window.close().await;

    let report = supervisor.shutdown().await;
    collector.abort();
    drop(booted);
    owner.close().await;
    database.cleanup().await;
    assert!(report.is_clean(), "clean daemon shutdown: {report:?}");
    assert_eq!(
        ran.total(),
        0,
        "idle daemon executed {} SQL: {:?}",
        ran.total(),
        ran.statements()
    );
}
