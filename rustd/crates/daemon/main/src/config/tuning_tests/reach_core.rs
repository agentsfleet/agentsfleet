//! The server, API, database, runner, turn, checkpoint and telemetry values.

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
    let tuning = tuned("[server]\nread_timeout_seconds=45")?;
    assert_eq!(tuning.server.read_timeout, Duration::from_secs(45));
    Ok(())
}

#[test]
fn api_values_reach_the_runtime() -> Checked {
    let tuning = tuned("[server]\ndefault_page_size=10\nmax_page_size=40")?;
    assert_eq!(
        (tuning.api.default_page_size, tuning.api.max_page_size),
        (10, 40)
    );
    Ok(())
}

/// Role pool overrides reach the resolved pool, and without them the
/// environment overrides the compiled defaults.
#[test]
fn database_role_values_and_environment_reach_the_pool() -> Checked {
    let file = "[database.api]\nmax_connections=12\nmin_connections=3\n\
                acquire_timeout_ms=7000\nconnect_timeout_ms=8000\n\
                idle_timeout_seconds=240\nmax_lifetime_seconds=540";
    let (file, environment) = (written(file)?, MapEnv::default());
    let pool = configured(&file, &environment)?.api_pool;
    assert_eq!((pool.max_connections, pool.min_connections), (12, 3));
    assert_eq!(pool.acquire_timeout_ms, 7_000);
    assert_eq!(pool.connect_timeout_ms, 8_000);
    assert_eq!(pool.idle_timeout_seconds, 240);
    assert_eq!(pool.max_lifetime_seconds, 540);
    let empty = written("")?;
    let environment = MapEnv::from_pairs([("DATABASE_POOL_SIZE", "4")]);
    let pool = configured(&empty, &environment)?.api_pool;
    assert_eq!((pool.max_connections, pool.min_connections), (4, 1));
    Ok(())
}

#[test]
fn runners_values_reach_the_runtime() -> Checked {
    let tuning = tuned("[runner.scheduling]\nturns_per_assignment_pass=8")?;
    assert_eq!(tuning.runners.turns_per_assignment_pass, 8);
    Ok(())
}

#[test]
fn turns_values_reach_the_runtime() -> Checked {
    let tuning = tuned("[fleet.turns]\nmax_queued_turns=10")?;
    assert_eq!(tuning.turns.max_queued_turns, 10);
    Ok(())
}

#[test]
fn checkpoint_ceilings_default_to_the_owners_numbers() -> Checked {
    const GIB: u64 = 1024 * 1024 * 1024;
    let defaults = tuned("")?.save_ceilings;
    assert_eq!(
        (defaults.turn, defaults.task_base, defaults.task_increment),
        (16 * GIB, 16 * GIB, 16 * GIB)
    );
    Ok(())
}

#[test]
fn telemetry_values_reach_the_runtime() -> Checked {
    let metrics = tuned("[telemetry]\nmax_metric_series=10")?.metrics;
    assert_eq!(metrics.max_metric_series, 10);
    Ok(())
}
