//! Each unsafe value refuses startup, naming its key.

use af_core::env::MapEnv;

use super::{Checked, configured, written};

/// Each line refuses startup, naming the key it refuses.
const REFUSED: &[(&str, &str)] = &[
    ("[server]\nread_timeout_seconds=0", "read_timeout_seconds"),
    ("[server]\nmax_page_size=0", "max_page_size"),
    ("[server]\ndefault_page_size=101", "default_page_size"),
    ("[database.api]\nmax_connections=0", "max_connections"),
    (
        "[database.api]\nmax_connections=4\nmin_connections=5",
        "min_connections",
    ),
    ("[database.api]\nmax_connections=262144", "max_connections"),
    (
        "[nats]\ndefault_wake_queue_size=8",
        "default_wake_queue_size",
    ),
    (
        "[nats]\nwake_queue_capacity_fleets=0",
        "wake_queue_capacity_fleets",
    ),
    (
        "[runner.scheduling]\nturns_per_assignment_pass=0",
        "turns_per_assignment_pass",
    ),
    ("[fleet.turns]\nmax_queued_turns=0", "max_queued_turns"),
    ("[telemetry]\nmax_metric_series=0", "max_metric_series"),
];

/// Large values are a deployment's to choose: only Postgres, the operating
/// system, a message's size, a provider or a number's own type bounds a
/// setting.
const LARGE: &str = "[server]\nmax_in_flight_requests=100000\nmax_sse_streams=100000\n\
    [database.api]\nmax_connections=100000\n\
    [database.migration]\nlock_max_attempts=2000\nlock_retry_interval_ms=600000\n\
    [memory.hybrid]\ningest_timeout_ms=600000\n\
    [nats]\nwake_queue_capacity_fleets=100000\n\
    [runner.run]\nttl_seconds=7200\n\
    [runner.sandboxes]\nmax_idle_park_seconds=172800\n\
    [runner.scheduling]\nmax_concurrent_recovery_assignments=200\n\
    [outbound.retries]\nmax_attempts=20\nmax_backoff_ms=60000\n\
    [telemetry]\nmetrics_export_interval_seconds=172800\ntrace_export_interval_seconds=7200\n\
    log_export_interval_seconds=7200\nexport_timeout_seconds=600\n\
    trace_queue_capacity=100000\nlog_queue_capacity=100000";

#[test]
fn a_large_value_is_a_deployments_to_choose() -> Checked {
    let (file, environment) = (written(LARGE)?, MapEnv::default());
    let loaded = configured(&file, &environment)?;
    assert_eq!(loaded.api_pool.max_connections, 100_000);
    Ok(())
}

#[test]
fn each_unsafe_value_refuses_startup_naming_its_key() -> Checked {
    for &(text, key) in REFUSED {
        let (file, environment) = (written(text)?, MapEnv::default());
        let outcome = configured(&file, &environment);
        assert!(outcome.is_err(), "{text:?} was accepted");
        let first = outcome.as_ref().err().map(|refused| &**refused);
        let details = std::iter::successors(first, |cause| cause.source())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            details.contains(key),
            "{text:?} refused without naming {key}: {details}"
        );
    }
    Ok(())
}
