//! Extended runner TOML tuning coverage: newly exposed recovery, context,
//! supervisor, sandbox, tools, guest, provider, egress, firecracker, and
//! telemetry keys, plus validation of the checked-in baremetal runner template.

use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use af_core::env::MapEnv;

use super::{ENV_CONFIG_FILE, Settings, load, read};

type Checked = Result<(), Box<dyn std::error::Error>>;

fn settings(text: &str) -> Result<Settings, Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(text.as_bytes())?;
    let path = file.path().to_str().ok_or("temp path is not UTF-8")?;
    read(&MapEnv::from_pairs([(ENV_CONFIG_FILE, path)]))
        .map_err(|status| format!("profile refused: {status:?}").into())
}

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
fn recovery_and_context_sections_override_defaults() -> Checked {
    let selected = settings(
        "[recovery]\n\
         transfer_timeout_seconds = 90\n\
         transfer_connect_timeout_seconds = 10\n\
         upload_concurrency = 6\n\
         upload_batch_mib = 48\n\
         download_concurrency = 12\n\
         pin_renew_lead_seconds = 120\n\
         [context]\n\
         safe_percent = 94\n\
         retain_recent_groups = 4\n\
         summary_output_tokens = 4_096\n\
         summary_max_bytes = 16_384\n",
    )?;
    let r = selected.tuning.recovery;
    assert_eq!(r.transfer_timeout, Duration::from_secs(90));
    assert_eq!(r.transfer_connect_timeout, Duration::from_secs(10));
    assert_eq!(r.upload_concurrency, 6);
    assert_eq!(
        r.upload_batch_bytes,
        6 * afr_supervisor::config::RecoveryTuning::MAX_OBJECT_BYTES
    );
    assert_eq!(r.download_concurrency, 12);
    assert_eq!(r.pin_renew_lead, Duration::from_secs(120));

    let c = selected.run_limits.context;
    assert_eq!(c.safe_percent, 94);
    assert_eq!(c.retain_recent_groups, 4);
    assert_eq!(c.summary_output_tokens, 4_096);
    assert_eq!(c.summary_max_bytes, 16_384);
    Ok(())
}

#[test]
fn supervisor_daemon_sandbox_and_firecracker_overrides_flow_through() -> Checked {
    let selected = settings(
        "[supervisor]\nshutdown_grace_seconds = 45\n\
         [daemon]\nactivity_flush_interval_ms = 500\nactivity_drain_timeout_seconds = 9\n\
         http3_skip_seconds = 60\nmax_udp_payload_bytes = 1_300\n\
         [daemon.stream.control]\nmax_buffered_bytes = 20_971_520\n\
         [daemon.stream.data]\nmax_buffered_bytes = 83_886_080\n\
         [sandbox]\nbuild_after_answer_timeout_seconds = 15\n\
         park_free_worker_reserve = 0\nshared_memory_share = 2\n\
         [firecracker]\nmke2fs = \"/sbin/mke2fs\"\ntoolbox_keep_releases = 4\n\
         warm_pool = 0\nwarm_pool_retry_min_ms = 250\nwarm_pool_retry_max_seconds = 45\n",
    )?;
    assert_eq!(
        selected.supervisor.shutdown_grace(),
        Duration::from_secs(45)
    );
    assert_eq!(
        selected.tuning.activity_flush_interval,
        Duration::from_millis(500)
    );
    assert_eq!(
        selected.tuning.activity_drain_timeout,
        Duration::from_secs(9)
    );
    assert_eq!(selected.tuning.http3_skip, Duration::from_secs(60));
    assert_eq!(selected.tuning.max_udp_payload_bytes, Some(1_300));
    assert_eq!(selected.tuning.frame_memory.control_bytes(), 20_971_520);
    assert_eq!(selected.tuning.frame_memory.data_bytes(), 83_886_080);
    assert_eq!(
        selected.tuning.build_after_answer_timeout,
        Duration::from_secs(15)
    );
    assert_eq!(selected.tuning.park_free_worker_reserve, 0);
    assert_eq!(selected.firecracker.shared_memory_share, 2);
    assert_eq!(selected.firecracker.mke2fs, PathBuf::from("/sbin/mke2fs"));
    assert_eq!(selected.firecracker.toolbox_keep_releases, 4);
    assert_eq!(selected.warm_pool, 0);
    assert_eq!(
        selected.warm_pool_retry,
        (Duration::from_millis(250), Duration::from_secs(45))
    );
    Ok(())
}

#[test]
fn tools_and_publication_extended_overrides_flow_through() -> Checked {
    let selected = settings(
        "[tools]\n\
         default_command_yield_ms = 4_000\nmin_empty_stdin_wait_ms = 2_000\n\
         protected_shell_processes = 4\ndefault_command_output_bytes = 20_000\n\
         web_fetch_max_bytes = 60_000\ndefault_grep_matches = 200\n\
         default_grep_line_chars = 800\ndefault_ls_entries = 250\n\
         default_find_entries = 750\ndefault_subagent_wait_seconds = 15\n\
         browser_timeout_seconds = 45\nbrowser_snapshot_max_bytes = 80_000\n\
         max_validation_timeout_seconds = 300\ncandidate_snapshot_timeout_seconds = 90\n\
         validation_output_max_kib = 64\n",
    )?;
    let t = selected.run_limits.tools;
    assert_eq!(t.default_yield, Duration::from_secs(4));
    assert_eq!(t.min_empty_stdin_yield, Duration::from_secs(2));
    assert_eq!(t.protected_sessions, 4);
    assert_eq!(t.default_output_bytes, 20_000);
    assert_eq!(t.web_fetch_max_bytes, 60_000);
    assert_eq!(t.default_grep_matches, 200);
    assert_eq!(t.default_grep_line_chars, 800);
    assert_eq!(t.default_ls_entries, 250);
    assert_eq!(t.default_find_entries, 750);
    assert_eq!(t.default_wait, Duration::from_secs(15));
    assert_eq!(selected.tuning.browser_timeout, Duration::from_secs(45));
    assert_eq!(selected.tuning.browser_snapshot_max_bytes, 80_000);
    let pub_limits = selected.run_limits.publication;
    assert_eq!(pub_limits.max_validation_timeout_seconds, 300);
    assert_eq!(
        pub_limits.candidate_snapshot_timeout,
        Duration::from_secs(90)
    );
    assert_eq!(pub_limits.validation_output_max_bytes, 64 * 1024);
    Ok(())
}

#[test]
fn guest_provider_and_egress_extended_overrides_flow_through() -> Checked {
    let selected = settings(
        "[guest]\ncall_timeout_seconds = 45\n\
         [provider]\ndecision_max_attempts = 1\ndecision_retry_backoff_ms = 500\n\
         evidence_summary_max_tokens = 1_024\nevidence_summary_timeout_seconds = 45\n\
         token_count_confirm_percent = 70\n\
         [egress]\nmax_response_mib = 4\ncredential_refresh_margin_seconds = 45\n\
         host_subnet_cidr = \"10.77.0.0/16\"\n",
    )?;
    assert_eq!(
        selected.firecracker.guest_call_timeout,
        Duration::from_secs(45)
    );
    assert_eq!(selected.tuning.decision_max_attempts, 1);
    assert_eq!(
        selected.tuning.decision_retry_backoff,
        Duration::from_millis(500)
    );
    assert_eq!(selected.run_limits.evidence.max_tokens, 1_024);
    assert_eq!(
        selected.run_limits.evidence.timeout,
        Duration::from_secs(45)
    );
    assert_eq!(selected.inference.count_confirm_percent(), 70);
    assert_eq!(selected.egress.max_response_bytes, 4 * 1024 * 1024);
    assert_eq!(
        selected.egress.credential_refresh_margin,
        Duration::from_secs(45)
    );
    assert_eq!(
        selected.tuning.egress_credential_refresh_margin,
        Duration::from_secs(45)
    );
    assert_eq!(selected.firecracker.host_subnet, [10, 77]);
    Ok(())
}

#[test]
fn host_subnet_cidr_refuses_malformed_and_non_private_inputs() -> Checked {
    for bad in [
        "10.69.1.0/16",
        "10.69.0.0/24",
        "10.69.0.0",
        "not-an-ip/16",
        "127.0.0.0/16",
    ] {
        refused_naming(
            &format!("[egress]\nhost_subnet_cidr = \"{bad}\"\n"),
            "host_subnet_cidr",
        )?;
    }
    Ok(())
}

#[test]
fn extended_validation_bounds_are_enforced() -> Checked {
    refused_naming(
        "[egress]\nrequest_timeout_seconds = 60\ncredential_refresh_margin_seconds = 30\n",
        "credential_refresh_margin_seconds",
    )?;
    refused_naming(
        "[tools]\nmax_shell_processes_per_run = 10\nprotected_shell_processes = 10\n",
        "protected_shell_processes",
    )?;
    refused_naming(
        "[recovery]\ntransfer_timeout_seconds = 10\ntransfer_connect_timeout_seconds = 11\n",
        "transfer_connect_timeout_seconds",
    )?;
    refused_naming("[recovery]\nupload_batch_mib = 7\n", "upload_batch_mib")?;
    refused_naming("[context]\nsafe_percent = 90\n", "safe_percent")?;
    refused_naming("[context]\nsafe_percent = 100\n", "safe_percent")?;
    refused_naming(
        "[context]\nsummary_max_bytes = 32_769\n",
        "summary_max_bytes",
    )?;
    refused_naming(
        "[provider]\ndecision_max_attempts = 3\n",
        "decision_max_attempts",
    )?;
    refused_naming(
        "[provider]\ntoken_count_confirm_percent = 0\n",
        "token_count_confirm_percent",
    )?;
    refused_naming(
        "[provider]\ntoken_count_confirm_percent = 101\n",
        "token_count_confirm_percent",
    )?;
    refused_naming(
        "[firecracker]\nwarm_pool_retry_min_ms = 2_000\nwarm_pool_retry_max_seconds = 1\n",
        "warm_pool_retry_min_ms",
    )?;
    Ok(())
}
