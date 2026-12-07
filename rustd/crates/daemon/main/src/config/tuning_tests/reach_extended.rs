//! Coverage for extended daemon TOML tuning knobs and cross-field refusals.

use std::time::Duration;

use af_core::env::MapEnv;

use super::{Checked, configured, tuned, written};

const EXTENDED_REFUSALS: &[(&str, &str)] = &[
    (
        "[server]\nbackground_task_join_timeout_seconds = 8\n\
         [telemetry.otlp]\nshutdown_flush_timeout_seconds = 8",
        "background_task_join_timeout_seconds",
    ),
    (
        "[server]\nmax_request_header_bytes = 8191",
        "max_request_header_bytes",
    ),
    (
        "[server]\nsse_resubscribe_min_backoff_ms = 6000\nsse_resubscribe_max_backoff_seconds = 5",
        "sse_resubscribe_min_backoff_ms",
    ),
    ("[nats]\nchannel_capacity = 0", "channel_capacity"),
    ("[runner.listener]\nmax_connections = 0", "max_connections"),
    ("[runner.run]\nfunds_check_ticks = 0", "funds_check_ticks"),
    (
        "[checkpoint.storage]\nbucket = 'only-bucket'",
        "checkpoint.storage",
    ),
    (
        "[turns]\nmax_queued_turns = 100\nbacklog_sample_every_turns = 101",
        "backlog_sample_every_turns",
    ),
    (
        "[turns.checkpoints]\nkeep_generations = 1",
        "keep_generations",
    ),
    (
        "[context]\nstage_chunk_threshold_percent = 91",
        "stage_chunk_threshold_percent",
    ),
    (
        "[outbound.claims]\nttl_seconds = 30\nrenew_interval_seconds = 11",
        "renew_interval_seconds",
    ),
    (
        "[auth]\ncapability_cache_ttl_seconds = 121\ncapability_stale_grace_minutes = 2",
        "capability_cache_ttl_seconds",
    ),
    ("[auth]\ninvite_ttl_days = 366", "invite_ttl_days"),
    (
        "[connectors.qstash]\ninitial_backoff_ms = 900\nmax_retry_delay_ms = 800",
        "initial_backoff_ms",
    ),
    (
        "[connectors.webhooks]\nmax_drift_seconds = 0",
        "max_drift_seconds",
    ),
];

#[test]
fn server_and_telemetry_extended_settings_reach_runtime() -> Checked {
    let file = written(
        "[server]\nmax_request_header_bytes = 32768\nshed_retry_after_seconds = 3\n\
         readyz_probe_timeout_seconds = 4\nsse_keep_alive_seconds = 20\n\
         sse_resubscribe_min_backoff_ms = 150\nsse_resubscribe_max_backoff_seconds = 8\n\
         background_task_join_timeout_seconds = 12\n\
         [telemetry]\nmax_sampled_models = 512\n\
         [telemetry.otlp]\nshutdown_flush_timeout_seconds = 10\n",
    )?;
    let environment = MapEnv::default();
    let config = configured(&file, &environment)?;
    let ops = &config.runtime.operations;
    let tuning = ops.tuning;
    assert_eq!(tuning.server.max_request_header_bytes, 32_768);
    assert_eq!(tuning.server.shed_retry_after_seconds, 3);
    assert_eq!(tuning.server.readyz_probe_timeout, Duration::from_secs(4));
    assert_eq!(tuning.server.sse_keep_alive, Duration::from_secs(20));
    assert_eq!(
        tuning.server.sse_resubscribe_min_backoff,
        Duration::from_millis(150)
    );
    assert_eq!(
        tuning.server.sse_resubscribe_max_backoff,
        Duration::from_secs(8)
    );
    assert_eq!(tuning.metrics.max_sampled_models, 512);
    assert_eq!(ops.telemetry.shutdown_flush_timeout_seconds, 10);
    Ok(())
}

#[test]
fn nats_and_runner_listener_settings_reach_runtime() -> Checked {
    let file = written(
        "[nats]\nchannel_capacity = 1024\nsubscription_capacity = 8192\n\
         connect_timeout_ms = 6000\npublish_deadline_ms = 400\n\
         debt_window_ms = 3000\ndebt_subjects_max = 8192\n\
         [runner.listener]\nmax_connections = 1024\nquic_listen_backlog = 256\n\
         [runner.run]\nfunds_check_ticks = 2\n\
         [runner.scheduling]\nrecovery_extra_pages_per_host = 6\n\
         [runners]\nsubscription_repair_min_backoff_ms = 200\n\
         command_resubscribe_min_backoff_ms = 150\ncommand_resubscribe_max_backoff_seconds = 9\n\
         fallback_renewals_in_flight = 4\n",
    )?;
    let environment = MapEnv::default();
    let config = configured(&file, &environment)?;
    let ops = &config.runtime.operations;
    let tuning = ops.tuning;
    assert_eq!(ops.nats_tuning.channel_capacity, 1024);
    assert_eq!(ops.nats_tuning.subscription_capacity, 8192);
    assert_eq!(ops.nats_tuning.connect_timeout_ms, 6000);
    assert_eq!(ops.nats_tuning.publish_deadline_ms, 400);
    assert_eq!(ops.nats_tuning.debt_window_ms, 3000);
    assert_eq!(ops.nats_tuning.debt_subjects_max, 8192);
    assert_eq!(tuning.listener.max_connections, 1024);
    assert_eq!(tuning.listener.quic_listen_backlog, 256);
    assert_eq!(tuning.listener.recovery_extra_pages_per_host, 6);
    assert_eq!(config.runtime.clock.funds_check_ticks(), 2);
    assert_eq!(tuning.runners.subscription_repair_min_backoff_ms, 200);
    assert_eq!(tuning.runners.command_resubscribe_min_backoff_ms, 150);
    assert_eq!(tuning.runners.command_resubscribe_max_backoff_seconds, 9);
    assert_eq!(tuning.runners.fallback_renewals_in_flight, 4);
    Ok(())
}

#[test]
fn checkpoint_turns_context_and_billing_settings_reach_runtime() -> Checked {
    let tuning = tuned(
        "[checkpoint]\nmax_tree_entries = 500000\n\
         [checkpoint.storage]\nsigning_concurrency = 8\nrequest_timeout_seconds = 90\n\
         http_client_timeout_seconds = 400\n\
         [checkpoint.maintenance]\nperiod_seconds = 600\npurge_concurrency = 6\n\
         [turns]\nmax_queued_turns = 500\nbacklog_sample_every_turns = 250\n\
         backlog_sample_interval_seconds = 7\nbacklog_refusing_sample_interval_ms = 250\n\
         [turns.checkpoints]\nkeep_generations = 3\nlink_ttl_minutes = 8\n\
         maintenance_page_size = 50\n\
         [context]\nmemory_checkpoint_every = 8\nstage_chunk_threshold_percent = 85\n\
         [billing]\nrun_nanos_per_sec = 200000\nestimate_floor_input_tokens = 200\n\
         estimate_floor_output_tokens = 300\nstarter_credit_nanodollars = 1000000000\n",
    )?;
    assert_eq!(tuning.checkpoint.max_tree_entries, 500_000);
    assert_eq!(tuning.checkpoint.signing_concurrency, 8);
    assert_eq!(tuning.checkpoint.request_timeout, Duration::from_secs(90));
    assert_eq!(
        tuning.checkpoint.http_client_timeout,
        Duration::from_secs(400)
    );
    assert_eq!(
        tuning.checkpoint.maintenance_period,
        Duration::from_secs(600)
    );
    assert_eq!(tuning.checkpoint.purge_concurrency, 6);
    assert_eq!(tuning.turns.backlog_sample_every_turns, Some(250));
    assert_eq!(tuning.turns.backlog_sample_interval_seconds, 7);
    assert_eq!(tuning.turns.backlog_refusing_sample_interval_ms, 250);
    assert_eq!(tuning.turns.checkpoints.keep_generations, 3);
    assert_eq!(tuning.turns.checkpoints.link_ttl_minutes, 8);
    assert_eq!(tuning.turns.checkpoints.maintenance_page_size, 50);
    assert_eq!(tuning.context.memory_checkpoint_every, 8);
    assert_eq!(tuning.context.stage_chunk_threshold_percent, 85);
    assert_eq!(tuning.billing.run_nanos_per_sec, 200_000);
    assert_eq!(tuning.billing.estimate_floor_input_tokens, 200);
    assert_eq!(tuning.billing.estimate_floor_output_tokens, 300);
    assert_eq!(tuning.billing.starter_credit_nanodollars, 1_000_000_000);
    Ok(())
}

#[test]
fn tasks_outbound_auth_and_connectors_settings_reach_runtime() -> Checked {
    let tuning = tuned(
        "[durable_tasks]\nread_timeout_seconds = 9\n\
         [durable_tasks.checkpoints]\nrestore_page_size = 50\nmax_history_bytes = 33554432\n\
         [durable_tasks.decisions]\nreserve_nanodollars = 40000000\nlogical_expiry_seconds = 45\n\
         [durable_tasks.effects]\npreparation_timeout_seconds = 120\n\
         [outbound]\nmax_in_flight_deliveries = 12\nlane_depth = 64\n\
         [outbound.claims]\nttl_seconds = 60\nrenew_interval_seconds = 15\n\
         [auth]\ncapability_cache_ttl_seconds = 120\ncapability_stale_grace_minutes = 20\n\
         capability_cache_count = 8192\ninvite_ttl_days = 14\n\
         [credentials]\nplatform_key_cache_count = 2048\nexchange_timeout_seconds = 15\n\
         token_expiry_skew_seconds = 90\n\
         [connectors.github]\napi_timeout_seconds = 15\nrate_limit_fallback_cooldown_seconds = 600\n\
         max_response_bytes = 4194304\n\
         [connectors.slack]\nclock_skew_seconds = 600\n\
         [connectors.qstash]\ninitial_backoff_ms = 100\nsync_fence_seconds = 45\n\
         [connectors.webhooks]\nmax_drift_seconds = 600\n",
    )?;
    assert_eq!(tuning.tasks.read_timeout_seconds, 9);
    assert_eq!(tuning.tasks.checkpoints.restore_page_size, 50);
    assert_eq!(tuning.tasks.checkpoints.max_history_bytes, 33_554_432);
    assert_eq!(tuning.tasks.decisions.reserve_nanodollars, 40_000_000);
    assert_eq!(tuning.tasks.decisions.logical_expiry_seconds, 45);
    assert_eq!(tuning.tasks.effects.preparation_timeout_seconds, 120);
    assert_eq!(tuning.outbound_limits.max_in_flight_deliveries, 12);
    assert_eq!(tuning.outbound_limits.lane_depth, 64);
    assert_eq!(tuning.outbound_limits.claim_ttl, Duration::from_secs(60));
    assert_eq!(tuning.outbound_limits.claim_renew, Duration::from_secs(15));
    assert_eq!(tuning.auth.capability_cache_ttl_seconds, 120);
    assert_eq!(tuning.auth.capability_stale_grace_minutes, 20);
    assert_eq!(tuning.auth.capability_cache_count, 8192);
    assert_eq!(tuning.auth.invite_ttl_days, 14);
    assert_eq!(tuning.credentials.platform_key_cache_count, 2048);
    assert_eq!(tuning.credentials.exchange_timeout_seconds, 15);
    assert_eq!(tuning.credentials.token_expiry_skew_seconds, 90);
    assert_eq!(tuning.github.api_timeout_seconds, 15);
    assert_eq!(tuning.github.rate_limit_fallback_cooldown_seconds, 600);
    assert_eq!(tuning.github.max_response_bytes, 4_194_304);
    assert_eq!(tuning.slack.clock_skew_seconds, 600);
    assert_eq!(tuning.qstash_sync_fence, Duration::from_secs(45));
    assert_eq!(tuning.webhooks.max_drift_seconds, 600);
    Ok(())
}

#[test]
fn extended_bounds_and_cross_field_rules_refuse_startup() -> Checked {
    for &(text, key) in EXTENDED_REFUSALS {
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
fn listener_and_checkpoint_tuning_defaults_match_settings() {
    let listener = crate::config::tuning::ListenerTuning::default();
    let checkpoint = crate::config::tuning::CheckpointTuning::default();
    let defaults = crate::config::tuning::Tuning::default();
    assert_eq!(listener.max_connections, defaults.listener.max_connections);
    assert_eq!(
        listener.quic_listen_backlog,
        defaults.listener.quic_listen_backlog
    );
    assert_eq!(
        checkpoint.signing_concurrency,
        defaults.checkpoint.signing_concurrency
    );
    assert_eq!(
        checkpoint.max_tree_entries,
        defaults.checkpoint.max_tree_entries
    );
}

#[test]
fn lowest_accepted_header_limit_builds_a_hyper_connection_builder() -> Checked {
    let tuning = tuned("[server]\nmax_request_header_bytes = 8192\n")?;
    assert_eq!(
        tuning.server.max_request_header_bytes,
        afd_api::MIN_REQUEST_HEADER_BYTES
    );
    let _builder = afd_api::connection_builder(
        tuning.server.read_timeout,
        tuning.server.max_request_header_bytes,
    );
    Ok(())
}
