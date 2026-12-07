//! Proves an explicit full runner profile setting every key to its documented
//! default matches loading an empty profile across every runtime struct.

use std::io::Write as _;

use af_core::env::MapEnv;

use super::{ENV_CONFIG_FILE, Settings, read};

type Checked = Result<(), Box<dyn std::error::Error>>;

/// Every runner TOML section set explicitly to its compiled default.
const FULL_DEFAULT_PROFILE: &str = r#"
[inference]
connect_timeout_seconds = 10
stream_idle_timeout_seconds = 300
[provider]
decision_connect_timeout_seconds = 3
decision_call_timeout_seconds = 12
decision_max_attempts = 2
decision_retry_backoff_ms = 250
evidence_summary_max_tokens = 2_048
evidence_summary_timeout_seconds = 30
token_count_timeout_seconds = 10
max_token_count_reply_kib = 16
token_count_confirm_percent = 80
[provider_retries]
max_attempts = 3
max_stream_open_attempts = 3
initial_backoff_ms = 1_000
max_retry_after_seconds = 60
[supervisor]
daemon_max_attempts = 5
daemon_initial_backoff_ms = 250
daemon_max_backoff_ms = 30_000
max_concurrent_file_operations = 2
shutdown_grace_seconds = 35
[daemon]
call_timeout_seconds = 20
max_activity_batches_held = 4
max_activity_batch_kib = 64
activity_flush_interval_ms = 250
activity_drain_timeout_seconds = 5
http3_skip_seconds = 30
[daemon.stream.control]
max_buffered_bytes = 16_777_216
[daemon.stream.data]
max_buffered_bytes = 67_108_864
[sandbox]
memory_mib = 2_048
disk_mib = 4_096
io_mib_per_second = 200
ready_timeout_seconds = 10
cpu_millicores = 2_000
pids_max = 512
park_resume_timeout_seconds = 2
build_after_answer_timeout_seconds = 20
park_free_worker_reserve = 1
shared_memory_share = 4
[firecracker]
firecracker = "/usr/local/bin/firecracker"
jailer = "/usr/local/bin/jailer"
kernel = "/usr/local/lib/agentsfleet/vmlinux"
initrd = "/usr/local/lib/agentsfleet/guest.cpio"
mke2fs = "/usr/sbin/mke2fs"
toolbox_keep_releases = 2
first_jail_id = 600_100_001
memory_overcommit = 4
disk_overcommit = 8
warm_pool = 4
warm_pool_retry_min_ms = 100
warm_pool_retry_max_seconds = 30
monitor_overhead_mib = 64
write_cache_mib = 256
[tools]
default_shell_timeout_seconds = 10
min_command_output_wait_ms = 250
max_command_output_wait_ms = 30_000
default_command_yield_ms = 10_000
min_empty_stdin_wait_ms = 5_000
max_shell_processes_per_run = 64
protected_shell_processes = 8
default_command_output_bytes = 40_000
web_fetch_max_bytes = 40_000
default_file_read_lines = 2_000
default_grep_matches = 100
default_grep_line_chars = 500
default_ls_entries = 500
default_find_entries = 1_000
max_image_dimension_px = 2_048
max_image_mib = 5
max_sleep_hours = 12
default_subagent_wait_seconds = 30
max_subagent_wait_seconds = 3_600
max_open_subagents = 6
max_subagent_depth = 2
max_file_read_mib = 8
output_edge_kib = 512
browser_timeout_seconds = 30
browser_snapshot_max_bytes = 40_000
max_validation_timeout_seconds = 600
candidate_snapshot_timeout_seconds = 60
validation_output_max_kib = 32
[guest]
max_frame_mib = 64
call_timeout_seconds = 30
[egress]
connect_timeout_seconds = 10
request_timeout_seconds = 30
max_redirects = 20
max_secret_mask_mib = 10
max_response_mib = 1
credential_refresh_margin_seconds = 30
host_subnet_cidr = "10.69.0.0/16"
[recovery]
transfer_timeout_seconds = 60
transfer_connect_timeout_seconds = 5
upload_concurrency = 4
upload_batch_mib = 32
download_concurrency = 8
pin_renew_lead_seconds = 90
[context]
safe_percent = 95
retain_recent_groups = 2
summary_output_tokens = 2_048
summary_max_bytes = 32_768
[telemetry]
max_spans_per_run = 256
max_spans_per_second = 128
[telemetry.otlp]
metrics_export_interval_seconds = 60
trace_export_interval_seconds = 5
log_export_interval_seconds = 1
trace_queue_capacity = 2_048
trace_batch_size = 512
log_queue_capacity = 2_048
log_batch_size = 512
shutdown_flush_timeout_seconds = 8
"#;

fn settings(text: &str) -> Result<Settings, Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(text.as_bytes())?;
    let path = file.path().to_str().ok_or("temp path is not UTF-8")?;
    read(&MapEnv::from_pairs([(ENV_CONFIG_FILE, path)]))
        .map_err(|status| format!("profile refused: {status:?}").into())
}

#[test]
fn full_default_runner_profile_matches_compiled_defaults() -> Checked {
    let from_template = settings(FULL_DEFAULT_PROFILE)?;
    let from_empty = settings("")?;
    assert_eq!(from_template.inference, from_empty.inference);
    assert_eq!(from_template.provider_retries, from_empty.provider_retries);
    assert_eq!(from_template.supervisor, from_empty.supervisor);
    assert_eq!(from_template.tuning, from_empty.tuning);
    assert_eq!(from_template.firecracker, from_empty.firecracker);
    assert_eq!(from_template.warm_pool, from_empty.warm_pool);
    assert_eq!(from_template.warm_pool_retry, from_empty.warm_pool_retry);
    assert_eq!(from_template.run_limits, from_empty.run_limits);
    assert_eq!(from_template.egress, from_empty.egress);
    assert_eq!(from_template.span_limits, from_empty.span_limits);
    assert_eq!(*from_template.telemetry, *from_empty.telemetry);
    Ok(())
}
