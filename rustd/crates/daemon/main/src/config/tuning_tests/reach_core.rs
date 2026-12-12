//! The server, API, database, bus, runner, turn, context and billing values.

use std::time::Duration;

use af_core::env::MapEnv;

use super::{Checked, Tuning, configured, tuned, written};

#[test]
fn an_empty_file_selects_the_compiled_defaults() -> Checked {
    let tuning = tuned("")?;
    assert_eq!(format!("{tuning:?}"), format!("{:?}", Tuning::default()));
    Ok(())
}

#[test]
fn server_values_reach_the_runtime() -> Checked {
    let tuning = tuned(
        "[server]\ndrain_timeout_seconds=7\n\
         background_task_join_timeout_seconds=12\nmax_live_activity_notices=2\n\
         max_request_body_mib=3\nread_timeout_seconds=45",
    )?;
    assert_eq!(tuning.server.drain_timeout, Duration::from_secs(7));
    assert_eq!(tuning.server.task_join_timeout, Duration::from_secs(12));
    assert_eq!(tuning.server.max_live_activity_notices, 2);
    assert_eq!(tuning.server.max_request_body, 3 * 1024 * 1024);
    assert_eq!(tuning.server.read_timeout, Duration::from_secs(45));
    Ok(())
}

#[test]
fn api_values_reach_the_runtime() -> Checked {
    let tuning = tuned(
        "[server]\ndefault_page_size=10\nmax_page_size=40\n\
         default_thread_page_size=5\nmax_thread_page_size=30",
    )?;
    assert_eq!(
        (tuning.api.default_page_size, tuning.api.max_page_size),
        (10, 40)
    );
    assert_eq!(
        (
            tuning.api.default_thread_page_size,
            tuning.api.max_thread_page_size
        ),
        (5, 30)
    );
    Ok(())
}

/// The file's pool values are defaults: the deployment's environment knob
/// still wins over them.
#[test]
fn database_values_are_defaults_the_environment_overrides() -> Checked {
    let file = "[database]\nmax_connections=12\nmin_connections=3\n\
                acquire_timeout_seconds=7\nconnect_timeout_seconds=8\n\
                idle_timeout_minutes=4\nmax_connection_lifetime_minutes=9";
    let (file, environment) = (written(file)?, MapEnv::default());
    let pool = configured(&file, &environment)?.api_pool;
    assert_eq!((pool.max_connections, pool.min_connections), (12, 3));
    assert_eq!(pool.acquire_timeout_ms, 7_000);
    assert_eq!(pool.connect_timeout_ms, 8_000);
    assert_eq!(pool.idle_timeout_seconds, 240);
    assert_eq!(pool.max_lifetime_seconds, 540);
    let environment = MapEnv::from_pairs([("DATABASE_POOL_SIZE", "2")]);
    let pool = configured(&file, &environment)?.api_pool;
    assert_eq!((pool.max_connections, pool.min_connections), (2, 2));
    Ok(())
}

#[test]
fn nats_values_bound_the_wake_queue() -> Checked {
    let tuning = tuned("[nats]\ndefault_wake_queue_size=8\nmax_wake_queue_size=128")?;
    assert_eq!(
        tuning.wake,
        afd_bus::wake::QueueBounds {
            default: 8,
            max: 128
        }
    );
    Ok(())
}

#[test]
fn runners_values_reach_the_runtime() -> Checked {
    let tuning = tuned(
        "[runner.stream]\nmax_message_mib=16\nmax_control_message_mib=1\n\
         [runner.scheduling]\nturns_per_assignment_pass=8\nmax_subscription_repair_backoff_seconds=2",
    )?;
    let runners = tuning.runners;
    assert_eq!(
        (runners.max_message_mib, runners.max_control_message_mib),
        (16, 1)
    );
    assert_eq!(
        (
            runners.turns_per_assignment_pass,
            runners.max_subscription_repair_backoff_seconds
        ),
        (8, 2)
    );
    Ok(())
}

#[test]
fn turns_values_reach_the_runtime() -> Checked {
    let tuning = tuned(
        "[fleet.turns]\nmax_runs_per_turn=5\nmax_queued_turns=10\nhistory_turns_per_page=7\n\
         [fleet.turns.checkpoints]\nretention_days=2\ntransfer_window_minutes=3\n\
         restore_pin_minutes=4\norphan_after_minutes=5",
    )?;
    let turns = tuning.turns;
    assert_eq!(
        (
            turns.max_runs_per_turn,
            turns.max_queued_turns,
            turns.history_turns_per_page
        ),
        (5, 10, 7)
    );
    let checkpoints = turns.checkpoints;
    assert_eq!(
        (
            checkpoints.retention_days,
            checkpoints.transfer_window_minutes,
            checkpoints.restore_pin_minutes,
            checkpoints.orphan_after_minutes
        ),
        (2, 3, 4, 5)
    );
    Ok(())
}

#[test]
fn context_values_reach_the_runtime() -> Checked {
    let tuning = tuned(
        "[context]\nsmall_model_max_tokens=1000\nlarge_model_min_tokens=2000\n\
         small_tool_window_count=1\ndefault_tool_window_count=2\nlarge_tool_window_count=3",
    )?;
    let context = tuning.context;
    assert_eq!(
        (
            context.small_model_max_tokens,
            context.large_model_min_tokens
        ),
        (1_000, 2_000)
    );
    assert_eq!(
        (
            context.small_tool_window_count,
            context.default_tool_window_count,
            context.large_tool_window_count
        ),
        (1, 2, 3)
    );
    Ok(())
}

#[test]
fn billing_values_reach_the_runtime() -> Checked {
    let tuning = tuned("[billing]\nprice_book_cache_count=7")?;
    let billing = tuning.billing;
    assert_eq!(billing.price_book_cache_count, 7);
    Ok(())
}
