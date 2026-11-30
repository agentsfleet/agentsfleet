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
    ("[api]\nmax_page_size=0", "max_page_size"),
    ("[api]\ndefault_page_size=101", "default_page_size"),
    (
        "[api]\nmax_thread_page_size=10\ndefault_thread_page_size=11",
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
    ("[nats]\nmax_wake_queue_size=32", "default_wake_queue_size"),
    ("[nats]\nmax_wake_queue_size=0", "max_wake_queue_size"),
    (
        "[nats]\nmax_wake_queue_size=100\nwake_queue_capacity_fleets=101",
        "wake_queue_capacity_fleets",
    ),
    ("[runners]\nmax_message_mib=0", "max_message_mib"),
    ("[runners]\nmax_message_mib=33", "max_message_mib"),
    (
        "[runners]\nmax_control_message_mib=3",
        "max_control_message_mib",
    ),
    (
        "[runners]\nturns_per_assignment_pass=0",
        "turns_per_assignment_pass",
    ),
    (
        "[runners]\nmax_subscription_repair_backoff_seconds=0",
        "max_subscription_repair_backoff_seconds",
    ),
    ("[turns]\nmax_runs_per_turn=0", "max_runs_per_turn"),
    ("[turns]\nmax_queued_turns=0", "max_queued_turns"),
    (
        "[turns]\nhistory_turns_per_page=0",
        "history_turns_per_page",
    ),
    ("[turns.checkpoints]\nretention_days=0", "retention_days"),
    (
        "[turns.checkpoints]\ntransfer_window_minutes=0",
        "transfer_window_minutes",
    ),
    (
        "[turns.checkpoints]\nrestore_pin_minutes=0",
        "restore_pin_minutes",
    ),
    (
        "[turns.checkpoints]\norphan_after_minutes=0",
        "orphan_after_minutes",
    ),
    (
        "[context]\nsmall_model_max_tokens=1000000",
        "small_model_max_tokens",
    ),
    (
        "[context]\nlarge_model_min_tokens=0",
        "large_model_min_tokens",
    ),
    (
        "[context]\nsmall_tool_window_count=0",
        "small_tool_window_count",
    ),
    (
        "[context]\ndefault_tool_window_count=0",
        "default_tool_window_count",
    ),
    (
        "[context]\nlarge_tool_window_count=0",
        "large_tool_window_count",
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
    ("[auth]\ncli_login_ttl_seconds=0", "cli_login_ttl_seconds"),
    (
        "[auth]\ncli_login_ttl_seconds=86401",
        "cli_login_ttl_seconds",
    ),
    (
        "[auth]\ncli_login_code_replay_seconds=86401",
        "cli_login_code_replay_seconds",
    ),
    (
        "[auth]\nmax_cli_login_code_attempts=0",
        "max_cli_login_code_attempts",
    ),
    (
        "[auth]\nmax_cli_login_code_attempts=11",
        "max_cli_login_code_attempts",
    ),
    (
        "[auth]\noauth_state_ttl_minutes=1441",
        "oauth_state_ttl_minutes",
    ),
    (
        "[auth]\nidentity_timeout_seconds=61",
        "identity_timeout_seconds",
    ),
    (
        "[auth]\njwks_fetch_timeout_seconds=0",
        "jwks_fetch_timeout_seconds",
    ),
    ("[auth]\njwks_cache_hours=25", "jwks_cache_hours"),
    (
        "[auth]\njwks_stale_grace_minutes=1441",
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
        "[credentials]\nassumed_token_ttl_minutes=1441",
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
    (
        "[connectors.qstash]\nattempt_timeout_ms=0",
        "attempt_timeout_ms",
    ),
    (
        "[connectors.qstash]\ncall_budget_seconds=0",
        "call_budget_seconds",
    ),
    (
        "[connectors.qstash]\ncall_budget_seconds=1",
        "call_budget_seconds",
    ),
    ("[connectors.qstash]\nmax_attempts=0", "max_attempts"),
    (
        "[connectors.qstash]\nmax_retry_delay_ms=0",
        "max_retry_delay_ms",
    ),
    ("[telemetry]\nmax_metric_series=0", "max_metric_series"),
    (
        "[telemetry]\nmetric_max_age_seconds=0",
        "metric_max_age_seconds",
    ),
];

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
