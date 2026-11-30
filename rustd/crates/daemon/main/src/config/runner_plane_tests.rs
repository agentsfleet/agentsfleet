//! The runner-plane file settings: buffer sizes, wake bounds, the pool floor
//! and the shutdown floors.

use std::io::Write as _;

use af_core::env::{EnvSource as _, MapEnv};

use super::ConfigBuilder;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// The runner-plane settings the Fly files carry, written out here so the
/// test owns its input.
const RUNNER_PLANE: &str = r#"
[runner.listener]
max_udp_payload_bytes = 1232
[runner.stream.control]
max_buffered_bytes = 16_777_216
[runner.stream.data]
max_buffered_bytes = 67_108_864
[nats]
wake_queue_capacity_fleets = 64
[telemetry]
log_level = "info"
"#;

/// `text` written to a file a test reads as its config.
fn plane_file(text: &str) -> Result<tempfile::NamedTempFile, std::io::Error> {
    let mut file = tempfile::NamedTempFile::new()?;
    write!(file, "{text}")?;
    Ok(file)
}

#[test]
fn a_runner_plane_file_sets_the_exact_buffer_and_wake_values() -> TestResult {
    let environment = MapEnv::default();
    let file = plane_file(RUNNER_PLANE)?;
    let source = ConfigBuilder::new(&environment)
        .file(Some(file.path()))
        .build()?;
    let limits = af_stream::MemoryLimits::from_env(source.environment())?;
    let (incoming, outgoing) = af_stream::Budget::duplex(limits);
    assert_eq!(
        incoming.available(af_wire::protocol::StreamKind::Control),
        8_388_608
    );
    assert_eq!(
        outgoing.available(af_wire::protocol::StreamKind::Work),
        33_554_432
    );
    let environment = source.environment();
    assert_eq!(
        environment
            .get("AGENTSFLEET_RUNNER_WAKE_QUEUE_CAPACITY")
            .as_deref(),
        Some("64")
    );
    assert_eq!(
        environment.get("AGENTSFLEET_LOG_LEVEL").as_deref(),
        Some("info")
    );
    assert_eq!(
        environment
            .get(super::super::preflight::runner_listener::MAX_UDP_PAYLOAD_BYTES)
            .as_deref(),
        Some("1232")
    );
    Ok(())
}

#[test]
fn a_runner_plane_file_naming_an_unknown_key_is_refused() -> TestResult {
    let environment = MapEnv::default();
    let file = plane_file("[runner.stream.control]\nmax_buffered_byte = 1\n")?;
    let refused = ConfigBuilder::new(&environment)
        .file(Some(file.path()))
        .build()
        .err()
        .ok_or("a misspelled key must refuse before startup")?;
    assert!(
        refused.to_string().contains("max_buffered_byte"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_buffer_budget_past_the_ceiling_is_refused() -> TestResult {
    let ceiling = af_stream::MemoryLimits::MAX_BUFFER_BYTES;
    let environment = MapEnv::default();
    let file = plane_file(&format!(
        "[runner.stream.data]\nmax_buffered_bytes = {}\n",
        ceiling + 1
    ))?;
    let refused = ConfigBuilder::new(&environment)
        .file(Some(file.path()))
        .build()
        .err()
        .ok_or("a budget above the ceiling must refuse before startup")?;
    assert!(
        refused
            .to_string()
            .contains("runner.stream.data.max_buffered_bytes"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_file_pool_floor_must_fit_the_selected_ceiling() -> TestResult {
    let mut file = tempfile::NamedTempFile::new()?;
    write!(
        file,
        "[database.api]\nmax_connections = 3\nmin_connections = 4"
    )?;
    let environment = MapEnv::default();
    let failure = ConfigBuilder::new(&environment)
        .file(Some(file.path()))
        .build()
        .err()
        .ok_or("an impossible pool floor must refuse before startup")?;
    assert_eq!(failure.knobs(), ["database.api"]);
    assert!(failure.to_string().contains("min_connections"));
    Ok(())
}

/// A drain shorter than a runner answer in flight, or a join shorter than the
/// telemetry flush, is refused rather than left to cut work at shutdown.
#[test]
fn shutdown_timeouts_below_their_floors_refuse_startup() -> TestResult {
    for contents in [
        "[server]\ndrain_timeout_seconds = 5",
        "[server]\nbackground_task_join_timeout_seconds = 8",
    ] {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(contents.as_bytes())?;
        let environment = MapEnv::default();
        let refused = ConfigBuilder::new(&environment)
            .file(Some(file.path()))
            .build();
        assert!(refused.is_err(), "{contents} was accepted");
    }
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(
        b"[server]\ndrain_timeout_seconds = 6\nbackground_task_join_timeout_seconds = 9",
    )?;
    let environment = MapEnv::default();
    let config = ConfigBuilder::new(&environment)
        .file(Some(file.path()))
        .build()?;
    let server = config.runtime.operations.tuning.server;
    assert_eq!(server.drain_timeout.as_secs(), 6);
    assert_eq!(server.task_join_timeout.as_secs(), 9);
    Ok(())
}
