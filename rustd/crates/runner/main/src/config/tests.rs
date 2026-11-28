use super::*;
use af_core::env::MapEnv;
use std::io::Write as _;

type Checked = Result<(), Box<dyn std::error::Error>>;

/// The values an installed runner's profile carries, written out here so the
/// test owns its input: each equals the built-in default.
const DEFAULT_PROFILE: &str = r"
[inference]
connect_timeout_seconds = 10
stream_idle_timeout_seconds = 300
[provider_retries]
max_attempts = 3
max_stream_open_attempts = 3
initial_backoff_ms = 1000
max_retry_after_seconds = 60
[supervisor]
daemon_max_attempts = 5
daemon_initial_backoff_ms = 250
daemon_max_backoff_ms = 30_000
max_concurrent_file_operations = 2
";

/// Reads `text` as the selected profile.
fn profile(text: &str) -> Result<Settings, Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(text.as_bytes())?;
    let path = file
        .path()
        .to_str()
        .ok_or("temp path is not UTF-8")?
        .to_owned();
    read(&MapEnv::from_pairs([(ENV_CONFIG_FILE, path.as_str())]))
        .map_err(|status| format!("profile refused: {status:?}").into())
}

#[test]
fn a_profile_of_the_defaults_selects_the_defaults() -> Checked {
    let selected = profile(DEFAULT_PROFILE)?;
    assert_eq!(
        selected.inference,
        af_providers::settings::Timeouts::DEFAULT
    );
    assert_eq!(
        selected.provider_retries,
        af_providers::settings::RetryPolicy::DEFAULT
    );
    assert_eq!(
        selected.supervisor,
        afr_supervisor::config::RuntimePolicy::DEFAULT
    );
    Ok(())
}

#[test]
fn a_profile_naming_an_unknown_key_is_refused() {
    assert!(profile("[supervisor]\nrenewal_interval = 5000\n").is_err());
}

#[test]
fn a_profile_with_a_value_of_the_wrong_type_is_refused() {
    assert!(profile("[inference]\nconnect_timeout_seconds = \"ten\"\n").is_err());
}

#[test]
fn a_blank_profile_variable_selects_the_defaults() -> Checked {
    let selected = read(&MapEnv::from_pairs([(ENV_CONFIG_FILE, "  ")]))
        .map_err(|status| format!("blank profile variable refused: {status:?}"))?;
    assert_eq!(
        selected.inference,
        af_providers::settings::Timeouts::DEFAULT
    );
    assert_eq!(
        selected.supervisor,
        afr_supervisor::config::RuntimePolicy::DEFAULT
    );
    Ok(())
}

#[test]
fn custom_profile_reaches_component_policies() -> Checked {
    let mut file = tempfile::NamedTempFile::new()?;
    write!(
        file,
        "[inference]\nconnect_timeout_seconds=2\nstream_idle_timeout_seconds=7\n\
        [provider_retries]\nmax_attempts=1\nmax_stream_open_attempts=1\n\
        [supervisor]\ndaemon_max_attempts=2\nmax_concurrent_file_operations=1"
    )?;
    let env = MapEnv::from_pairs([(ENV_CONFIG_FILE, file.path().to_str().ok_or("UTF-8 path")?)]);
    let selected = read(&env).map_err(|status| format!("custom profile refused: {status:?}"))?;
    assert_eq!(selected.inference.connect().as_secs(), 2);
    assert_eq!(selected.inference.stream_idle().as_secs(), 7);
    assert_ne!(
        selected.provider_retries,
        af_providers::settings::RetryPolicy::DEFAULT
    );
    assert_eq!(selected.supervisor.settings().daemon_max_attempts, 2);
    assert_eq!(
        selected
            .supervisor
            .settings()
            .max_concurrent_file_operations,
        1
    );
    Ok(())
}

const INVALID_PROFILES: &[(&str, &str)] = &[
    (
        "[inference]\nconnect_timeout_seconds=0",
        "connect_timeout_seconds",
    ),
    (
        "[inference]\nstream_idle_timeout_seconds=3601",
        "stream_idle_timeout_seconds",
    ),
    ("[provider_retries]\nmax_attempts=0", "max_attempts"),
    (
        "[provider_retries]\nmax_stream_open_attempts=11",
        "max_stream_open_attempts",
    ),
    (
        "[supervisor]\ndaemon_initial_backoff_ms=100\ndaemon_max_backoff_ms=99",
        "daemon_initial_backoff_ms",
    ),
    (
        // The runner renews on its heartbeat round, so no key sets a renewal cadence.
        "[supervisor]\nrenewal_interval_ms = 5000",
        "renewal_interval_ms",
    ),
    (
        "[supervisor]\nmax_concurrent_file_operations=0",
        "max_concurrent_file_operations",
    ),
    ("[supervisor]\nmax_workers=16", "max_workers"),
    ("[secrets]\ntoken=1", "secrets"),
    ("[broken", "valid TOML"),
];

#[test]
fn invalid_or_unknown_settings_refuse_before_connecting() -> Checked {
    for &(invalid, field) in INVALID_PROFILES {
        let mut file = tempfile::NamedTempFile::new()?;
        write!(file, "{invalid}")?;
        let env =
            MapEnv::from_pairs([(ENV_CONFIG_FILE, file.path().to_str().ok_or("UTF-8 path")?)]);
        let failure = load(&env)
            .err()
            .ok_or("invalid profile must refuse loading")?;
        assert_eq!(failure.code(), af_core::error_code::STARTUP_ENV_CHECK);
        let details = std::iter::successors(Some(&failure as &dyn std::error::Error), |cause| {
            cause.source()
        })
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        assert!(details.contains(field), "expected {field}: {details}");
        let Err(status) = read(&env) else {
            return Err("invalid profile must refuse startup".into());
        };
        assert_eq!(status, ExitCode::FAILURE);
    }
    Ok(())
}

#[test]
fn missing_profile_retains_the_read_failure_and_selected_path() -> Checked {
    let path = "/definitely-missing-runner-profile";
    let env = MapEnv::from_pairs([(ENV_CONFIG_FILE, path)]);
    let failure = load(&env)
        .err()
        .ok_or("missing profile must refuse loading")?;
    assert_eq!(failure.code(), af_core::error_code::STARTUP_ENV_CHECK);
    assert!(failure.to_string().contains(path));
    assert!(
        std::error::Error::source(&failure)
            .and_then(|cause| cause.downcast_ref::<std::io::Error>())
            .is_some_and(|cause| cause.kind() == std::io::ErrorKind::NotFound)
    );
    let Err(status) = read(&env) else {
        return Err("missing profile must refuse startup".into());
    };
    assert_eq!(status, ExitCode::FAILURE);
    Ok(())
}

#[test]
fn test_the_firecracker_section_overcommits_four_to_one_with_a_pool_of_four() -> Checked {
    const MIB: u64 = 1024 * 1024;
    let selected = profile("")?;
    assert_eq!(selected.firecracker.memory_overcommit, 4);
    assert_eq!(selected.firecracker.disk_overcommit, 8);
    assert_eq!(selected.warm_pool, 4);
    assert_eq!(selected.firecracker.monitor_overhead_bytes, 64 * MIB);
    assert_eq!(selected.firecracker.write_cache_bytes, 256 * MIB);
    assert_eq!(selected.firecracker.limits, selected.tuning.limits);
    let chosen = profile(
        "[firecracker]\nmemory_overcommit = 2\ndisk_overcommit = 3\nwarm_pool = 1\n\
         monitor_overhead_mib = 96\nwrite_cache_mib = 128\n",
    )?;
    assert_eq!(chosen.firecracker.memory_overcommit, 2);
    assert_eq!(chosen.firecracker.disk_overcommit, 3);
    assert_eq!(chosen.warm_pool, 1);
    assert_eq!(chosen.firecracker.monitor_overhead_bytes, 96 * MIB);
    assert_eq!(chosen.firecracker.write_cache_bytes, 128 * MIB);
    // A first jail user of 0 would run a monitor as root.
    for zero in [
        "memory_overcommit = 0",
        "disk_overcommit = 0",
        "warm_pool = 0",
        "first_jail_id = 0",
        "monitor_overhead_mib = 0",
        "write_cache_mib = 0",
    ] {
        assert!(
            profile(&format!("[firecracker]\n{zero}\n")).is_err(),
            "{zero}"
        );
    }
    Ok(())
}

/// The `[volume]` section names the block layer and a new workspace's chunk
/// size: unset, ublk in 8 MiB chunks; a smaller power of two cuts new
/// volumes that way; a layer no build serves, a size that is no power of
/// two or holds more than one object, and an unknown key are refused.
#[test]
fn the_volume_section_selects_the_layer_and_a_new_volumes_chunk_size() -> Checked {
    let unset = profile(DEFAULT_PROFILE)?.firecracker.volume;
    assert_eq!(unset, afr_volume::VolumeTuning::default());
    assert_eq!(unset.chunk_bytes.get(), 8 * 1024 * 1024);

    let chosen = profile("[volume]\nlayer = \"ublk\"\nchunk_size_mib = 1\n")?;

    assert_eq!(chosen.firecracker.volume.layer, afr_volume::Layer::Ublk);
    assert_eq!(chosen.firecracker.volume.chunk_bytes.get(), 1024 * 1024);
    for refused in [
        "[volume]\nlayer = \"vhost_user_blk\"\n",
        "[volume]\nchunk_size_mib = 3\n",
        "[volume]\nchunk_size_mib = 16\n",
        "[volume]\nchunk_size_mib = 0\n",
        "[volume]\nchunk_bytes = 1048576\n",
    ] {
        assert!(profile(refused).is_err(), "{refused}");
    }
    Ok(())
}
