//! Each unsafe value refuses startup, naming its key.

use af_core::env::MapEnv;

use super::{Checked, configured, written};

/// Each line refuses startup, naming the key it refuses.
const REFUSED: &[(&str, &str)] = &[
    ("[server]\ndrain_timeout_seconds=0", "drain_timeout_seconds"),
    (
        "[server]\nbackground_task_join_timeout_seconds=0",
        "background_task_join_timeout_seconds",
    ),
    (
        "[server]\nmax_live_activity_notices=0",
        "max_live_activity_notices",
    ),
    ("[server]\nmax_request_body_mib=0", "max_request_body_mib"),
    ("[server]\nread_timeout_seconds=0", "read_timeout_seconds"),
    ("[server]\nmax_page_size=0", "max_page_size"),
    ("[server]\ndefault_page_size=101", "default_page_size"),
    (
        "[server]\nmax_thread_page_size=10\ndefault_thread_page_size=11",
        "default_thread_page_size",
    ),
    ("[database]\nmax_connections=0", "max_connections"),
    (
        "[database]\nmax_connections=4\nmin_connections=5",
        "min_connections",
    ),
    (
        "[database]\nacquire_timeout_seconds=0",
        "acquire_timeout_seconds",
    ),
    (
        "[database]\nconnect_timeout_seconds=0",
        "connect_timeout_seconds",
    ),
    ("[database]\nidle_timeout_minutes=0", "idle_timeout_minutes"),
    (
        "[database]\nmax_connection_lifetime_minutes=0",
        "max_connection_lifetime_minutes",
    ),
    ("[database]\nmax_connections=262144", "max_connections"),
    (
        "[nats]\ndefault_wake_queue_size=0",
        "default_wake_queue_size",
    ),
    (
        "[nats]\nwake_queue_capacity_fleets=0",
        "wake_queue_capacity_fleets",
    ),
    ("[runner.stream]\nmax_message_mib=0", "max_message_mib"),
    ("[runner.stream]\nmax_message_mib=33", "max_message_mib"),
    (
        "[runner.stream]\nmax_control_message_mib=3",
        "max_control_message_mib",
    ),
    (
        "[runner.scheduling]\nturns_per_assignment_pass=0",
        "turns_per_assignment_pass",
    ),
    (
        "[runner.scheduling]\nmax_subscription_repair_backoff_seconds=0",
        "max_subscription_repair_backoff_seconds",
    ),
    ("[fleet.turns]\nmax_runs_per_turn=0", "max_runs_per_turn"),
    ("[fleet.turns]\nmax_queued_turns=0", "max_queued_turns"),
    (
        "[fleet.turns]\nhistory_turns_per_page=0",
        "history_turns_per_page",
    ),
    (
        "[fleet.turns.checkpoints]\nretention_days=0",
        "retention_days",
    ),
    (
        "[fleet.turns.checkpoints]\ntransfer_window_minutes=0",
        "transfer_window_minutes",
    ),
    (
        "[fleet.turns.checkpoints]\nrestore_pin_minutes=0",
        "restore_pin_minutes",
    ),
    (
        "[fleet.turns.checkpoints]\norphan_after_minutes=0",
        "orphan_after_minutes",
    ),
    (
        "[billing]\nprice_book_cache_count=0",
        "price_book_cache_count",
    ),
    ("[durable_tasks]\nslice_seconds=0", "slice_seconds"),
    (
        "[durable_tasks]\noperation_timeout_seconds=0",
        "operation_timeout_seconds",
    ),
    (
        "[durable_tasks]\nterminal_retention_days=0",
        "terminal_retention_days",
    ),
    (
        "[durable_tasks.checkpoints]\nkeep_generations=0",
        "keep_generations",
    ),
    (
        "[durable_tasks.checkpoints]\nupload_link_ttl_minutes=0",
        "upload_link_ttl_minutes",
    ),
    (
        "[durable_tasks.checkpoints]\ndownload_link_ttl_minutes=0",
        "download_link_ttl_minutes",
    ),
    (
        "[durable_tasks.checkpoints]\ntransfer_window_minutes=0",
        "transfer_window_minutes",
    ),
    (
        "[durable_tasks.checkpoints]\nobjects_per_delete_call=0",
        "objects_per_delete_call",
    ),
    (
        "[fleet.create]\nreplay_window_hours=0",
        "replay_window_hours",
    ),
    (
        "[checkpoint]\nturn_save_ceiling_bytes=0",
        "turn_save_ceiling_bytes",
    ),
    (
        "[checkpoint]\ntask_base_save_ceiling_bytes=0",
        "task_base_save_ceiling_bytes",
    ),
    (
        "[checkpoint]\ntask_increment_save_ceiling_bytes=0",
        "task_increment_save_ceiling_bytes",
    ),
    (
        "[auth]\noauth_state_ttl_minutes=0",
        "oauth_state_ttl_minutes",
    ),
    (
        "[auth]\nidentity_timeout_seconds=0",
        "identity_timeout_seconds",
    ),
    (
        "[auth]\njwks_fetch_timeout_seconds=0",
        "jwks_fetch_timeout_seconds",
    ),
    ("[auth]\njwks_cache_hours=0", "jwks_cache_hours"),
    (
        "[auth]\njwks_stale_grace_minutes=0",
        "jwks_stale_grace_minutes",
    ),
    (
        "[auth]\njwks_min_refresh_seconds=0",
        "jwks_min_refresh_seconds",
    ),
    ("[credentials]\ntoken_cache_count=0", "token_cache_count"),
    (
        "[credentials]\nplatform_key_cache_minutes=0",
        "platform_key_cache_minutes",
    ),
    (
        "[credentials]\nassumed_token_ttl_minutes=0",
        "assumed_token_ttl_minutes",
    ),
    (
        "[connectors.github]\ninstallation_token_ttl_minutes=61",
        "installation_token_ttl_minutes",
    ),
    (
        "[connectors.github]\ninstallation_token_ttl_minutes=0",
        "installation_token_ttl_minutes",
    ),
    (
        "[connectors.slack]\npost_timeout_seconds=0",
        "post_timeout_seconds",
    ),
    (
        "[connectors.slack]\nanswer_check_timeout_seconds=0",
        "answer_check_timeout_seconds",
    ),
    (
        "[connectors.slack]\nthread_read_timeout_ms=0",
        "thread_read_timeout_ms",
    ),
    (
        "[connectors.mail]\nsend_timeout_seconds=0",
        "send_timeout_seconds",
    ),
    ("[telemetry]\nmax_metric_series=0", "max_metric_series"),
];

/// Values past every number this project once chose. A deployment that wants
/// one gets it: only Postgres, the operating system, a message's size, a
/// provider or a number's own type bounds a setting.
const LARGE: &str = "[server]\nmax_in_flight_requests=100000\nmax_sse_streams=100000\n\
    [database]\nmax_connections=100000\n\
    [database.migration]\nlock_max_attempts=2000\nlock_retry_interval_ms=600000\n\
    [memory.hybrid]\ningest_timeout_ms=600000\n\
    [nats]\nwake_queue_capacity_fleets=100000\n\
    [runner.run]\nttl_seconds=7200\n\
    [runner.sandboxes]\nmax_idle_park_seconds=172800\n\
    [runner.scheduling]\nmax_concurrent_recovery_assignments=200\n\
    [auth]\noauth_state_ttl_minutes=2880\nidentity_timeout_seconds=120\n\
    jwks_fetch_timeout_seconds=120\njwks_cache_hours=48\njwks_stale_grace_minutes=2880\n\
    jwks_min_refresh_seconds=172800\n\
    [credentials]\nassumed_token_ttl_minutes=2880\n\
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
