//! Parity fixture verifying every section and key deployed in Fly TOML files resolves cleanly.

use std::io::Write as _;

use af_core::env::{EnvSource as _, MapEnv};

use super::ConfigBuilder;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn fly_deployment_files_parse_and_resolve_all_keys() -> TestResult {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(FLY_DEPLOYMENT_SETTINGS.as_bytes())?;
    let environment = MapEnv::default();
    let config = ConfigBuilder::new(&environment)
        .file(Some(file.path()))
        .build()?;
    assert_eq!(config.environment().get("PORT").as_deref(), Some("3000"));
    assert_eq!(
        config
            .environment()
            .get("AGENTSFLEET_MAX_IN_FLIGHT_REQUESTS")
            .as_deref(),
        Some("256")
    );
    assert_eq!(
        config.environment().get("SSE_MAX_STREAMS").as_deref(),
        Some("256")
    );
    assert_eq!(
        config.runtime.operations.tuning.server.read_timeout,
        std::time::Duration::from_secs(300)
    );
    assert_eq!(
        (
            config.runtime.operations.tuning.api.default_page_size,
            config.runtime.operations.tuning.api.max_page_size,
        ),
        (50, 100)
    );
    assert_eq!(
        (
            config.api_pool.max_connections,
            config.api_pool.min_connections,
            config.api_pool.acquire_timeout_ms,
            config.api_pool.connect_timeout_ms,
            config.api_pool.idle_timeout_seconds,
            config.api_pool.max_lifetime_seconds,
            config.api_pool.ping_after_idle_ms,
        ),
        (100, 1, 5_000, 10_000, 600, 1_800, 1_000)
    );
    assert_eq!(
        (
            config.migrator_pool.max_connections,
            config.migrator_pool.min_connections,
        ),
        (1, 0)
    );
    assert_eq!(
        config.runtime.operations.tuning.turns.max_queued_turns,
        100_000
    );
    assert_eq!(
        config
            .runtime
            .operations
            .tuning
            .runners
            .turns_per_assignment_pass,
        64
    );
    assert_eq!(config.runtime.assignments.get(), 8);
    assert!(config.runtime.resume_from_checkpoint);
    assert_eq!(
        config.runtime.operations.tuning.metrics.max_metric_series,
        4_096
    );
    assert_eq!(
        config
            .runtime
            .operations
            .telemetry
            .log_export_interval_seconds,
        5
    );
    assert_eq!(
        config.runtime.operations.telemetry.export_timeout_seconds,
        Some(10)
    );
    Ok(())
}

/// Exact section and key set of `deploy/fly/agentsfleetd-{dev,prod}/agentsfleetd.toml`.
const FLY_DEPLOYMENT_SETTINGS: &str = r#"
[server]
port = 3000
api_url = "https://api-dev.agentsfleet.net"
app_url = "https://app-dev.agentsfleet.net"
max_in_flight_requests = 256
max_sse_streams = 256
read_timeout_seconds = 300
default_page_size = 50
max_page_size = 100

[identity]
issuer = "https://clerk.example.test"
audience = "https://api-dev.agentsfleet.net"
client_id = "fixture-client-id"
api = "https://api.clerk.com/v1"

[mcp]
resource_url = "https://mcp-dev.agentsfleet.net/mcp"

[database.api]
max_connections = 100
min_connections = 1
acquire_timeout_ms = 5000
connect_timeout_ms = 10000
idle_timeout_seconds = 600
max_lifetime_seconds = 1800
ping_after_idle_ms = 1000

[database.migration]
max_connections = 1
min_connections = 0
acquire_timeout_ms = 5000
connect_timeout_ms = 10000
idle_timeout_seconds = 600
max_lifetime_seconds = 1800
ping_after_idle_ms = 1000
lock_max_attempts = 30
lock_retry_interval_ms = 1000

[nats]
wake_queue_capacity_fleets = 1_024

[fleet.turns]
max_queued_turns = 100_000

[outbound.retries]
max_attempts = 3
initial_backoff_ms = 200
max_backoff_ms = 800

[checkpoint.storage]
endpoint = "https://0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com"
bucket = "agentsfleet-checkpoints-dev"
credential_name = "storage-r2"

[runner.listener]
address = "[::]:4443"
tls_cert_file = "/etc/agentsfleet/runner-stream/server-chain.pem"
tls_key_file = "/etc/agentsfleet/runner-stream/server.key"
max_udp_payload_bytes = 1232

[runner.stream.control]
max_buffered_bytes = 16_777_216

[runner.stream.data]
max_buffered_bytes = 67_108_864

[runner.scheduling]
max_concurrent_recovery_assignments = 8
turns_per_assignment_pass = 64

[runner.run]
ttl_seconds = 45

[runner.health]
heartbeat_interval_seconds = 15
offline_after_seconds = 135
healthy_before_uncordon_seconds = 30

[runner.sandboxes]
max_idle_park_seconds = 600

[runner.recovery]
resume_from_checkpoint = true

[telemetry]
log_level = "info"
max_metric_series = 4_096
otlp_endpoint = "http://otelcol-dev.internal:4318"
metrics_export_interval_seconds = 60
trace_export_interval_seconds = 5
log_export_interval_seconds = 5
export_timeout_seconds = 10
trace_queue_capacity = 2_048
trace_batch_size = 512
log_queue_capacity = 2_048
log_batch_size = 512
"#;
