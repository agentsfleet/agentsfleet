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

/// Deleted micro-tuning sections and keys refuse startup rather than being
/// silently ignored.
const RETIRED: &[&str] = &[
    "[auth]\noauth_state_ttl_minutes=5",
    "[credentials]\ntoken_cache_count=10",
    "[apps.github]\ninstallation_token_ttl_minutes=30",
    "[apps.slack]\npost_timeout_seconds=2",
    "[apps.mail]\nsend_timeout_seconds=4",
    "[billing]\nprice_book_cache_count=7",
    "[durable_tasks]\nslice_seconds=60",
    "[durable_tasks.checkpoints]\nkeep_generations=2",
    "[durable_tasks.checkpoints.build_cache]\nenabled=true",
    "[fleet.create]\nreplay_window_hours=2",
    "[fleet.turns]\nmax_runs_per_turn=5",
    "[fleet.turns]\nhistory_turns_per_page=7",
    "[fleet.turns.checkpoints]\nretention_days=2",
    "[checkpoint]\ncipher=\"plain\"",
    "[checkpoint]\nturn_save_ceiling_bytes=5",
    "[checkpoint]\ntask_base_save_ceiling_bytes=6",
    "[checkpoint]\ntask_increment_save_ceiling_bytes=7",
    "[server]\ndefault_thread_page_size=5",
    "[server]\nmax_thread_page_size=30",
    "[server]\ndrain_timeout_seconds=15",
    "[server]\nbackground_task_join_timeout_seconds=10",
    "[server]\nmax_live_activity_notices=2",
    "[server]\nmax_request_body_mib=3",
    "[runner.stream]\nmax_message_mib=16",
    "[runner.stream]\nmax_control_message_mib=1",
    "[runner.scheduling]\nmax_subscription_repair_backoff_seconds=2",
    "[telemetry]\nposthog_host=\"https://events.example.com\"",
    "[database]\nmax_connections=12",
    "[database]\nmin_connections=3",
    "[database]\nacquire_timeout_seconds=7",
    "[database]\nconnect_timeout_seconds=8",
    "[database]\nidle_timeout_minutes=4",
    "[database]\nmax_connection_lifetime_minutes=9",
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

#[test]
fn deleted_micro_tuning_sections_and_keys_refuse_startup() -> Checked {
    for &text in RETIRED {
        let (file, environment) = (written(text)?, MapEnv::default());
        let outcome = configured(&file, &environment);
        assert!(outcome.is_err(), "{text:?} was accepted");
    }
    Ok(())
}
