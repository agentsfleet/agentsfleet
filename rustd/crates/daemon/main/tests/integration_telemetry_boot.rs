//! Real boot sampling and failure flush with an exclusively owned subscriber.
#![expect(
    clippy::expect_used,
    reason = "integration preconditions must fail the test loudly"
)]

use std::time::Duration;

use af_core::env::{EnvSource as _, MapEnv, ProcessEnv};
use agentsfleetd::{BootFailure, Supervisor};
use axum::Json;
use axum::extract::{Path, State};
use axum::routing::post;
use serde_json::Value;
use tokio::sync::mpsc;

type Delivery = (String, Value);

async fn collect(
    Path(signal): Path<String>,
    State(sent): State<mpsc::UnboundedSender<Delivery>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let _accepted = sent.send((signal, body));
    Json(serde_json::json!({}))
}

fn environment(database: &str, endpoint: &str) -> MapEnv {
    let bus = afd_bus::test_util::lane_url()
        .expect("the lane's NATS seeds: scene through make test-integration-rustd");
    environment_over(database, &bus, endpoint)
}

/// The same environment with `bus` as the seed list.
fn environment_over(database: &str, bus: &str, endpoint: &str) -> MapEnv {
    let pairs: Vec<_> = [
        ("DATABASE_URL_API", database.to_owned()),
        ("NATS_URL", bus.to_owned()),
        (
            "ENCRYPTION_MASTER_KEY",
            agentsfleetd::test_util::SESSION_PEPPER
                .first()
                .expect("fixture pepper")
                .1
                .to_owned(),
        ),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint.to_owned()),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json".to_owned()),
        ("OTEL_EXPORTER_OTLP_TIMEOUT", "1000".to_owned()),
        ("DATABASE_ACQUIRE_TIMEOUT_MS", "1250".to_owned()),
    ]
    .into_iter()
    .chain(
        agentsfleetd::test_util::SESSION_PEPPER
            .into_iter()
            .chain(agentsfleetd::test_util::IDENTITY)
            .chain(agentsfleetd::test_util::runner_stream::environment())
            .map(|(name, value)| (name, value.to_owned())),
    )
    .collect();
    MapEnv::from_pairs(pairs.iter().map(|(name, value)| (*name, value.as_str())))
}

fn metrics(body: &Value) -> impl Iterator<Item = &Value> {
    body["resourceMetrics"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|resource| resource["scopeMetrics"].as_array().into_iter().flatten())
        .flat_map(|scope| scope["metrics"].as_array().into_iter().flatten())
}

fn has_event(body: &Value, event: &str) -> bool {
    body["resourceLogs"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|resource| resource["scopeLogs"].as_array().into_iter().flatten())
        .flat_map(|scope| scope["logRecords"].as_array().into_iter().flatten())
        .any(|record| {
            record["eventName"] == event
                || record["attributes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|pair| {
                        pair["key"] == "event"
                            && pair.pointer("/value/stringValue").and_then(Value::as_str)
                                == Some(event)
                    })
        })
}

async fn collector() -> (
    String,
    mpsc::UnboundedReceiver<Delivery>,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("collector socket");
    let endpoint = format!("http://{}", listener.local_addr().expect("bound address"));
    let (sent, received) = mpsc::unbounded_channel();
    let collector = tokio::spawn(async move {
        axum::serve(
            listener,
            axum::Router::new()
                .route("/v1/{signal}", post(collect))
                .with_state(sent),
        )
        .await
        .expect("collector serves until aborted");
    });
    (endpoint, received, collector)
}

/// The reader's first periodic export lands one collect interval after boot;
/// the margin covers boot and the collector round trip.
const FIRST_EXPORT: Duration = Duration::from_secs(15);

async fn live_samples(received: &mut mpsc::UnboundedReceiver<Delivery>) {
    tokio::time::timeout(af_otlp::COLLECT_INTERVAL + FIRST_EXPORT, async {
        // Only Linux has `/proc/self/statm`; every other host reports no
        // resident reading by design (`the_resident_reading_is_a_measurement_or_nothing`),
        // so the wait asks for one only where one can exist.
        let mut resident = !cfg!(target_os = "linux");
        let mut pools = false;
        while !(resident && pools) {
            let (signal, body) = received.recv().await.expect("collector remains live");
            if signal == "metrics" {
                for metric in metrics(&body) {
                    let name = metric["name"].as_str().unwrap_or_default();
                    assert!(
                        name != "agentsfleet_model_catalog_snapshot_age_seconds"
                            && name != "agentsfleet_model_limit_tokens"
                            && name != "agentsfleet_model_route_capability"
                            && name != "agentsfleet_model_catalog_clipped"
                            && name != "agentsfleet_schedules",
                        "retired DB-polled metric must not be exported: {name}"
                    );
                    if name == "agentsfleet_process_resident_memory_bytes" {
                        resident |= metric
                            .pointer("/gauge/dataPoints")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .any(|point| {
                                point["asInt"]
                                    .as_str()
                                    .and_then(|value| value.parse::<u64>().ok())
                                    .is_some_and(|value| value > 0)
                            });
                    }
                    pools |= name == "agentsfleet_db_pool_connections";
                }
            }
        }
    })
    .await
    .expect("sampler publishes in-process memory and pool readings without DB polling");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn boot_exports_live_snapshots_and_flushes_before_returning_a_dependency_failure() {
    assert!(agentsfleetd::logs::install(&MapEnv::default()));
    let (endpoint, mut received, collector) = collector().await;
    let database = ProcessEnv.get("TEST_DATABASE_URL").expect("lane database");
    let mut supervisor = Supervisor::new();
    let booted = agentsfleetd::serve::boot(&environment(&database, &endpoint), 0, &mut supervisor)
        .await
        .expect("real daemon boot");

    live_samples(&mut received).await;
    let report = supervisor.shutdown().await;
    assert!(report.is_clean(), "{report:?}");
    drop(booted);
    while received.try_recv().is_ok() {}

    let mut failed = Supervisor::new();
    let failure = agentsfleetd::serve::boot(
        &environment_over(&database, "nats://127.0.0.1:1", &endpoint),
        0,
        &mut failed,
    )
    .await
    .expect_err("an unreachable bus refuses boot after the database opened");
    assert!(matches!(failure, BootFailure::Bus(_)));
    assert_eq!(failure.code(), af_core::error_code::STARTUP_BUS_CONNECT);
    assert_eq!(failed.inventory(), Vec::<&str>::new());
    // The flush has finished when boot returns; do not await another export.
    let mut initialized = false;
    while let Ok((signal, body)) = received.try_recv() {
        initialized |= signal == "logs" && has_event(&body, "pool_initialized");
    }
    assert!(
        initialized,
        "failed boot must deliver its buffered pool record"
    );
    collector.abort();
}
