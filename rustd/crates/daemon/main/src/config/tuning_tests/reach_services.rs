//! The durable task, checkpoint, sign-in, credential, connector and telemetry
//! values.

use std::time::Duration;

use af_core::env::MapEnv;

use super::{Checked, configured, tuned, written};

#[test]
fn durable_tasks_values_reach_the_runtime() -> Checked {
    let tuning = tuned(
        "[durable_tasks]\nslice_seconds=60\noperation_timeout_seconds=6\nterminal_retention_days=1\n\
         [durable_tasks.checkpoints]\nkeep_generations=2\nupload_link_ttl_minutes=3\n\
         download_link_ttl_minutes=4\ntransfer_window_minutes=8\nrestore_pin_minutes=5\n\
         orphan_after_minutes=6\nobjects_per_delete_call=7",
    )?;
    let tasks = tuning.tasks;
    assert_eq!(
        (
            tasks.slice_seconds,
            tasks.operation_timeout_seconds,
            tasks.terminal_retention_days
        ),
        (60, 6, 1)
    );
    let checkpoints = tasks.checkpoints;
    assert_eq!(
        (
            checkpoints.keep_generations,
            checkpoints.upload_link_ttl_minutes,
            checkpoints.download_link_ttl_minutes,
            checkpoints.transfer_window_minutes,
        ),
        (2, 3, 4, 8)
    );
    assert_eq!(
        (
            checkpoints.restore_pin_minutes,
            checkpoints.orphan_after_minutes,
            checkpoints.objects_per_delete_call
        ),
        (5, 6, 7)
    );
    Ok(())
}

#[test]
fn fleet_create_values_reach_the_runtime() -> Checked {
    let create = tuned("[fleet.create]\nreplay_window_hours=2")?.fleet_create;
    assert_eq!(create.replay_window_hours, 2);
    Ok(())
}

#[test]
fn checkpoint_ceilings_default_to_the_owners_numbers_and_reach_the_runtime() -> Checked {
    const GIB: u64 = 1024 * 1024 * 1024;
    let defaults = tuned("")?.save_ceilings;
    assert_eq!(
        (defaults.turn, defaults.task_base, defaults.task_increment),
        (16 * GIB, 16 * GIB, GIB)
    );
    let named = tuned(
        "[checkpoint]\nturn_save_ceiling_bytes=5\ntask_base_save_ceiling_bytes=6\n\
         task_increment_save_ceiling_bytes=7",
    )?
    .save_ceilings;
    assert_eq!(
        (named.turn, named.task_base, named.task_increment),
        (5, 6, 7)
    );
    Ok(())
}

#[test]
fn auth_values_reach_the_runtime() -> Checked {
    let auth = tuned(
        "[auth]\ncli_login_ttl_seconds=120\ncli_login_code_replay_seconds=30\n\
         max_cli_login_code_attempts=3\noauth_state_ttl_minutes=4\nidentity_timeout_seconds=6\n\
         jwks_fetch_timeout_seconds=7\njwks_cache_hours=2\n\
         jwks_stale_grace_minutes=9\njwks_min_refresh_seconds=11",
    )?
    .auth;
    assert_eq!(
        (
            auth.cli_login_ttl_seconds,
            auth.cli_login_code_replay_seconds,
            auth.max_cli_login_code_attempts
        ),
        (120, 30, 3)
    );
    assert_eq!(auth.oauth_state_ttl_minutes, 4);
    assert_eq!(
        (
            auth.identity_timeout_seconds,
            auth.jwks_fetch_timeout_seconds
        ),
        (6, 7)
    );
    assert_eq!(
        (
            auth.jwks_cache_hours,
            auth.jwks_stale_grace_minutes,
            auth.jwks_min_refresh_seconds
        ),
        (2, 9, 11)
    );
    Ok(())
}

#[test]
fn credentials_and_connector_values_reach_the_runtime() -> Checked {
    let tuning = tuned(
        "[credentials]\ntoken_cache_count=10\nplatform_key_cache_minutes=2\n\
         assumed_token_ttl_minutes=3\n\
         [connectors.github]\ninstallation_token_ttl_minutes=30\n\
         [connectors.slack]\npost_timeout_seconds=2\nanswer_check_timeout_seconds=1\n\
         thread_read_timeout_ms=700\n\
         [connectors.mail]\nsend_timeout_seconds=4",
    )?;
    assert_eq!(
        (
            tuning.credentials.token_cache_count,
            tuning.credentials.platform_key_cache_minutes,
            tuning.credentials.assumed_token_ttl_minutes
        ),
        (10, 2, 3)
    );
    assert_eq!(
        tuning.minting().lifetimes.assumed_access,
        Duration::from_mins(3)
    );
    assert_eq!(tuning.github.installation_token_ttl_minutes, 30);
    let slack = tuning.slack;
    assert_eq!(
        (
            slack.post_timeout_seconds,
            slack.answer_check_timeout_seconds,
            slack.thread_read_timeout_ms
        ),
        (2, 1, 700)
    );
    assert_eq!(tuning.mail.send_timeout_seconds, 4);
    Ok(())
}

#[test]
fn qstash_values_reach_the_scheduler_retry_policy() -> Checked {
    let file = written(
        "[connectors.qstash]\nattempt_timeout_ms=900\ncall_budget_seconds=5\n\
         max_attempts=2\nmax_retry_delay_ms=300",
    )?;
    let environment = MapEnv::default();
    let config = configured(&file, &environment)?;
    assert_eq!(
        Some(config.runtime.operations.scheduler_retries),
        afd_cron::qstash::RetryPolicy::new(
            2,
            Duration::from_millis(900),
            afd_cron::qstash::FIRST_DELAY,
            Duration::from_millis(300),
            Duration::from_secs(5),
            afd_cron::SYNC_RUN,
        )
    );
    let empty = written("")?;
    let defaults = configured(&empty, &environment)?;
    assert_eq!(
        defaults.runtime.operations.scheduler_retries,
        afd_cron::qstash::RetryPolicy::DEFAULT
    );
    Ok(())
}

#[test]
fn telemetry_values_reach_the_runtime() -> Checked {
    let metrics = tuned("[telemetry]\nmax_metric_series=10\nmetric_max_age_seconds=30")?.metrics;
    assert_eq!(metrics.max_metric_series, 10);
    assert_eq!(metrics.metric_max_age, Duration::from_secs(30));
    Ok(())
}
