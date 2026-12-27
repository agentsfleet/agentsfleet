//! Each section's values reach the component built from them, and each
//! unsafe value, or a key the runner does not read, refuses startup.

use std::io::Write as _;
use std::time::Duration;

use af_core::env::MapEnv;
use afr_guest_client::GuestAgent as _;

use super::{ENV_CONFIG_FILE, Settings, load, read};

type Checked = Result<(), Box<dyn std::error::Error>>;

/// Reads `text` as the selected profile.
fn settings(text: &str) -> Result<Settings, Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(text.as_bytes())?;
    let path = file.path().to_str().ok_or("temp path is not UTF-8")?;
    read(&MapEnv::from_pairs([(ENV_CONFIG_FILE, path)]))
        .map_err(|status| format!("profile refused: {status:?}").into())
}

/// Whether `text` refuses loading, naming `field`.
fn refused_naming(text: &str, field: &str) -> Checked {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(text.as_bytes())?;
    let path = file.path().to_str().ok_or("temp path is not UTF-8")?;
    let env = MapEnv::from_pairs([(ENV_CONFIG_FILE, path)]);
    let failure = load(&env)
        .err()
        .ok_or_else(|| format!("{text} must refuse"))?;
    let details = std::iter::successors(Some(&failure as &dyn std::error::Error), |cause| {
        cause.source()
    })
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    assert!(
        details.contains(field),
        "{text}: expected {field} in {details}"
    );
    assert!(read(&env).is_err(), "{text} must refuse startup");
    Ok(())
}

#[test]
fn an_empty_profile_selects_todays_values() -> Checked {
    let selected = settings("")?;
    assert_eq!(selected.tuning, afr_supervisor::config::Tuning::DEFAULT);
    assert_eq!(
        selected.firecracker.ready_timeout,
        afr_engine::DEFAULT_READY_TIMEOUT
    );
    assert_eq!(
        selected.firecracker.io_bytes_per_second,
        afr_cgroup::DEFAULT_IO_BYTES_PER_SECOND
    );
    assert_eq!(selected.run_limits, afr_agent::RunLimits::DEFAULT);
    assert_eq!(
        selected.inference,
        af_providers::settings::Timeouts::DEFAULT
    );
    assert_eq!(selected.firecracker.sizes, af_guest_wire::Sizes::DEFAULT);
    Ok(())
}

#[test]
fn sandbox_values_reach_the_limits_and_the_engine() -> Checked {
    let selected = settings(
        "[sandbox]\nmemory_mib = 512\ndisk_mib = 1_024\nio_mib_per_second = 50\n\
         ready_timeout_seconds = 4\ncpu_millicores = 3_000\npids_max = 64\n",
    )?;
    let limits = selected.tuning.limits;
    assert_eq!(limits.memory_bytes, 512 * 1024 * 1024);
    assert_eq!(limits.disk_bytes, 1024 * 1024 * 1024);
    assert_eq!((limits.cpu_millis, limits.pids), (3_000, 64));
    // The engine grants every microVM the same limits the supervisor asks.
    assert_eq!(selected.firecracker.limits, limits);
    assert_eq!(selected.firecracker.io_bytes_per_second, 50 * 1024 * 1024);
    assert_eq!(selected.firecracker.ready_timeout, Duration::from_secs(4));
    Ok(())
}

#[test]
fn tools_values_reach_the_run_limits() -> Checked {
    let selected = settings(
        "[tools]\nmax_command_output_wait_ms = 5_000\nmax_shell_processes_per_run = 16\n\
         default_file_read_lines = 500\nmax_image_dimension_px = 1_024\nmax_image_mib = 2\n",
    )?;
    let limits = selected.run_limits;
    assert_eq!(limits.tools.max_yield, Duration::from_secs(5));
    assert_eq!(limits.max_sessions, 16);
    assert_eq!(limits.tools.default_read_lines, 500);
    assert_eq!(limits.tools.max_image_dimension, 1024);
    assert_eq!(limits.tools.max_image_bytes, 2 * 1024 * 1024);
    Ok(())
}

#[test]
fn guest_sizes_reach_the_engine_and_the_tools() -> Checked {
    let selected = settings(
        "[tools]\nmax_file_read_mib = 2\noutput_edge_kib = 64\n\n\
         [guest]\nmax_frame_mib = 16\n",
    )?;
    let sizes = af_guest_wire::Sizes {
        max_read_bytes: 2 * 1024 * 1024,
        edge_bytes: 64 * 1024,
        max_frame_bytes: 16 * 1024 * 1024,
    };
    // The engine starts every guest agent with what the tools word their
    // limits by.
    assert_eq!(selected.firecracker.sizes, sizes);
    assert_eq!(selected.run_limits.sizes, sizes);
    Ok(())
}

/// The guest agent's command line, as `agentsfleet-guest` reads it.
#[derive(clap::Parser)]
struct Guest {
    #[command(flatten)]
    entry: af_guest_wire::GuestEntry,
}

/// A runner told to read 1 MiB at a time starts its guest agent so: the
/// guest agent cuts a 2 MiB file at 1 MiB, though the call asks for all of it.
#[tokio::test]
async fn the_agent_uses_the_sizes_the_runner_sent() -> Checked {
    let selected = settings("[tools]\nmax_file_read_mib = 1\n")?;
    let sizes = selected.firecracker.sizes;
    // What the engine tells the guest agent, as the agent reads it back.
    let told = af_guest_wire::GuestEntry::new(1, 1, sizes).arguments();
    let argv = std::iter::once("agentsfleet-guest".into()).chain(told);
    let entry = <Guest as clap::Parser>::try_parse_from(argv)?.entry;
    let scratch = tempfile::tempdir()?;
    let (socket, root) = (scratch.path().join("agent.sock"), scratch.path().join("w"));
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("big.bin"), vec![b'x'; 2 * 1024 * 1024])?;
    let server = afg_agent::bind(&socket)?.with_sizes(entry.sizes());
    let serving = tokio::spawn(async move { server.serve(&root).await });
    let client =
        afr_guest_client::Client::connect_within(&socket, Duration::from_secs(5), sizes).await?;

    let read = client.read_file("big.bin", u64::MAX).await?;

    assert_eq!(
        read.data.len(),
        1024 * 1024,
        "cut at the size the runner sent"
    );
    assert!(read.truncated, "the file runs past one read");
    drop(client);
    serving.await??;
    Ok(())
}

#[test]
fn provider_values_reach_decisions() -> Checked {
    let selected = settings(
        "[provider]\ndecision_connect_timeout_seconds = 2\ndecision_call_timeout_seconds = 300\n",
    )?;
    assert_eq!(selected.tuning.decision.connect, Duration::from_secs(2));
    assert_eq!(selected.tuning.decision.physical, Duration::from_secs(300));
    // `[inference]` keeps its own keys beside `[provider]`'s.
    assert_eq!(
        selected.inference.connect(),
        af_providers::settings::Timeouts::DEFAULT.connect()
    );
    Ok(())
}

/// Every count, size and timeout refuses zero.
const ZEROES: &[(&str, &str)] = &[
    ("sandbox", "memory_mib"),
    ("sandbox", "disk_mib"),
    ("sandbox", "io_mib_per_second"),
    ("sandbox", "ready_timeout_seconds"),
    ("sandbox", "cpu_millicores"),
    ("sandbox", "pids_max"),
    ("tools", "max_command_output_wait_ms"),
    ("tools", "max_shell_processes_per_run"),
    ("tools", "default_file_read_lines"),
    ("tools", "max_image_dimension_px"),
    ("tools", "max_image_mib"),
    ("tools", "max_file_read_mib"),
    ("tools", "output_edge_kib"),
    ("guest", "max_frame_mib"),
    ("provider", "decision_connect_timeout_seconds"),
    ("provider", "decision_call_timeout_seconds"),
];

#[test]
fn every_zero_count_size_and_timeout_is_refused() -> Checked {
    for (section, key) in ZEROES {
        refused_naming(&format!("[{section}]\n{key} = 0\n"), key)?;
    }
    Ok(())
}

/// A setting has no highest value unless a dependency or the operating system
/// holds no more, so a large one is the host's to set.
#[test]
fn a_large_value_is_the_hosts_to_choose() -> Checked {
    let selected = settings(
        "[inference]\nconnect_timeout_seconds = 600\nstream_idle_timeout_seconds = 7_200\n\
         [provider_retries]\nmax_attempts = 20\nmax_stream_open_attempts = 20\n\
         initial_backoff_ms = 120_000\nmax_retry_after_seconds = 900\n\
         [supervisor]\ndaemon_max_attempts = 20\ndaemon_max_backoff_ms = 60_000\n\
         max_concurrent_file_operations = 64\n\
         [sandbox]\nmemory_mib = 2_097_152\n",
    )?;
    assert_eq!(selected.inference.stream_idle(), Duration::from_hours(2));
    Ok(())
}

#[test]
fn values_past_their_bounds_are_refused() -> Checked {
    // A shell-process cap the most recently used, never pruned, would overrun.
    refused_naming(
        "[tools]\nmax_shell_processes_per_run = 8\n",
        "max_shell_processes_per_run",
    )?;
    // A decision call timeout past the protocol's 5-minute ceiling (`DT03`).
    refused_naming(
        "[provider]\ndecision_call_timeout_seconds = 301\n",
        "decision_call_timeout_seconds",
    )?;
    // A frame a full directory listing would not fit in.
    refused_naming("[guest]\nmax_frame_mib = 6\n", "max_frame_mib")?;
    // More processors than Firecracker's 32 virtual CPUs.
    refused_naming("[sandbox]\ncpu_millicores = 32_001\n", "cpu_millicores")?;
    // A process cap past the kernel's `PID_MAX_LIMIT`, which `pids.max` refuses.
    refused_naming("[sandbox]\npids_max = 4_194_305\n", "pids_max")?;
    // A frame too short to carry one whole read as base64.
    refused_naming(
        "[tools]\nmax_file_read_mib = 12\n\n[guest]\nmax_frame_mib = 16\n",
        "max_frame_mib",
    )?;
    Ok(())
}

/// Keys the runner does not read (`docs/architecture/config_reference.md`),
/// including removed dead/redundant sections and knobs.
const NOT_READ: &[(&str, &str)] = &[
    ("sandbox", "server_grace_seconds"),
    ("sandbox", "far_connect_timeout_seconds"),
    ("sandbox", "max_attach_attempts"),
    ("sandbox", "min_retry_delay_ms"),
    ("sandbox", "max_retry_delay_seconds"),
    ("sandbox", "park_resume_timeout_seconds"),
    ("tools", "default_shell_timeout_seconds"),
    ("tools", "max_sleep_hours"),
    ("tools", "max_subagent_wait_seconds"),
    ("tools", "max_open_subagents"),
    ("tools", "max_subagent_depth"),
    ("tools", "mcp_call_timeout_seconds"),
    ("egress", "connect_timeout_seconds"),
    ("egress", "request_timeout_seconds"),
    ("egress", "max_redirects"),
    ("egress", "max_secret_mask_mib"),
    ("egress", "max_response_mib"),
    ("egress", "max_construction_mib"),
    ("egress", "max_target_kib"),
    ("daemon", "call_timeout_seconds"),
    ("daemon", "max_activity_batches_held"),
    ("daemon", "max_activity_batch_kib"),
    ("daemon", "max_report_mib"),
    ("daemon", "max_activity_kib"),
    ("durable_tasks.checkpoints.build_cache", "enabled"),
];

#[test]
fn keys_the_runner_does_not_read_are_refused() -> Checked {
    for (section, key) in NOT_READ {
        let field = section.split('.').next().unwrap_or(section);
        let expected = if matches!(field, "egress" | "daemon" | "durable_tasks") {
            field
        } else {
            key
        };
        refused_naming(&format!("[{section}]\n{key} = 1\n"), expected)?;
    }
    Ok(())
}
