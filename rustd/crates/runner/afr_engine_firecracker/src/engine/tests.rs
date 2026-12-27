#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use af_guest_wire::Sizes;
use af_wire::runner::{Isolation, SandboxEngine};
use afr_cgroup::RunCgroup;
use afr_engine::{Engine as _, Environment, Limits, Root};
use afr_image::{HostTools, Toolbox};

use super::{FirecrackerConfig, FirecrackerEngine};
use crate::config::{
    Binaries, DISK_OVERCOMMIT, FIRST_JAIL_ID, FirecrackerTuning, MEMORY_OVERCOMMIT,
    MONITOR_OVERHEAD_BYTES, WRITE_CACHE_BYTES,
};

/// A sandbox the first engine would be running: a directory its identifier names.
const LIVE: &str = "0198f0c2-7a3e-7c1d-9b2e-000000000001";
/// What a guest's initial file system holds, and the SHA-256 that names it.
const INITRD: &[u8] = b"an initial file system";
const INITRD_SHA256: &str = "171dbd505f3d85a7e919a45c702a2619a181e1254ce183a5785223e47535230a";

/// The engine's tuning as a runner's file sets it by default.
pub(super) fn tuning() -> FirecrackerTuning {
    FirecrackerTuning {
        binaries: Binaries::default(),
        first_jail_id: FIRST_JAIL_ID,
        ready_timeout: Duration::from_secs(1),
        io_bytes_per_second: 1,
        sizes: Sizes::DEFAULT,
        limits: Limits::DEFAULT,
        memory_overcommit: MEMORY_OVERCOMMIT,
        disk_overcommit: DISK_OVERCOMMIT,
        monitor_overhead_bytes: MONITOR_OVERHEAD_BYTES,
        write_cache_bytes: WRITE_CACHE_BYTES,
    }
}

/// An engine states what it is and where its guests run before it builds
/// one: a hardware VM, rooted on the verified toolbox its digest names and
/// served by the guest agent its initial file system's digest names.
#[tokio::test]
async fn the_engine_states_a_hardware_vm_rooted_on_the_toolbox_its_digest_names() {
    let root = tempfile::tempdir().unwrap();
    let initrd = root.path().join("guest.cpio");
    fs::write(&initrd, INITRD).unwrap();
    let binaries = Binaries {
        initrd,
        ..Binaries::default()
    };
    let engine = FirecrackerEngine::new(FirecrackerConfig {
        tuning: FirecrackerTuning {
            binaries,
            ..tuning()
        },
        toolbox: Arc::new(Toolbox::at(
            root.path().join("toolbox"),
            "digest".to_owned(),
        )),
        cgroup_root: root.path().join("cgroup"),
        state_dir: root.path().join("runs"),
        tools: HostTools::default(),
    })
    .unwrap();

    let stated = engine.capabilities();
    let environment = engine.environment().await.unwrap();

    assert_eq!(
        (stated.engine, stated.isolation),
        (SandboxEngine::Firecracker, Isolation::HardwareVm)
    );
    assert_eq!(
        environment,
        Environment {
            engine: SandboxEngine::Firecracker,
            root: Root::Toolbox {
                digest: "digest".into()
            },
            guest_agent: Some(INITRD_SHA256.into()),
        }
    );
    assert_eq!(
        environment.root.toolbox(),
        Some("digest"),
        "the root a checkpoint records"
    );
}

/// A second runner started over a serving one's state directory is refused
/// naming the lock, before its boot sweep runs: the first one's sandbox
/// directory, which that sweep would remove as a leftover, is untouched. Once
/// the first is gone, the next engine takes the directory and sweeps it.
#[test]
fn a_second_engine_over_a_held_state_directory_is_refused_and_sweeps_nothing() {
    let root = tempfile::tempdir().unwrap();
    let state_dir = root.path().join("runs");
    let config = FirecrackerConfig {
        tuning: tuning(),
        toolbox: Arc::new(Toolbox::at(
            root.path().join("toolbox"),
            "digest".to_owned(),
        )),
        cgroup_root: root.path().join("cgroup"),
        state_dir: state_dir.clone(),
        tools: HostTools::default(),
    };
    let first = FirecrackerEngine::new(config.clone()).unwrap();
    let live = state_dir.join(LIVE);
    fs::create_dir(&live).unwrap();
    fs::write(live.join("workspace.img"), b"a running guest's disk").unwrap();

    let refused = FirecrackerEngine::new(config.clone()).unwrap_err();

    let reason = refused.detail();
    assert!(reason.contains("another runner serves"), "{reason}");
    assert!(reason.contains("runs/engine.lock"), "{reason}");
    assert_eq!(
        fs::read(live.join("workspace.img")).unwrap(),
        b"a running guest's disk"
    );
    drop(first);
    drop(FirecrackerEngine::new(config).unwrap());
    assert!(!live.exists(), "a directory nobody holds is a leftover");
}

/// A monitor is throttled at its guest memory plus the 64 MiB monitor
/// overhead, what admission reserves, and capped 256 MiB above for the
/// host's cache of the guest's unsaved image writes: the throttle sits above
/// the guest's own memory, and a write burst is written back before the cap
/// kills it. A file choosing other room moves both.
#[test]
fn a_monitors_cgroup_throttles_at_its_reservation_and_caps_above_it() {
    const MIB: u64 = 1024 * 1024;
    let chosen = FirecrackerTuning {
        monitor_overhead_bytes: 96 * MIB,
        write_cache_bytes: 128 * MIB,
        ..tuning()
    };
    // pin test: the values Indy ruled for a 2 GiB and a 512 MiB guest, then
    // a 512 MiB guest under a file's own room
    for (tuned, guest, high, max) in [
        (tuning(), 2_048, 2_112, 2_368),
        (tuning(), 512, 576, 832),
        (chosen, 512, 608, 736),
    ] {
        let root = tempfile::tempdir().unwrap();
        let granted = Limits {
            memory_bytes: guest * MIB,
            ..Limits::DEFAULT
        };
        let monitor = super::build::monitor_limits(&granted, &tuned);

        RunCgroup::create(root.path(), LIVE, &monitor, tuned.write_cache_bytes).unwrap();

        let dir = root.path().join(LIVE);
        let read =
            |file: &str| -> u64 { fs::read_to_string(dir.join(file)).unwrap().parse().unwrap() };
        assert_eq!(
            read("memory.high"),
            high * MIB,
            "{guest} MiB guest's throttle"
        );
        assert_eq!(read("memory.max"), max * MIB, "{guest} MiB guest's cap");
        assert_eq!(
            monitor.memory_bytes,
            high * MIB,
            "admission reserves the throttle"
        );
    }
}

/// The run's process cap is the tenant's: the monitor's cgroup, which holds
/// Firecracker's own vCPU and I/O threads, gets no `pids.max` from it, and
/// the guest entry carries it to the tenant leaf inside the guest.
#[test]
fn the_process_cap_reaches_the_guests_tenant_leaf_and_never_the_monitor() {
    let root = tempfile::tempdir().unwrap();
    let tuned = tuning();
    let granted = Limits {
        pids: 7,
        ..Limits::DEFAULT
    };

    RunCgroup::create(
        root.path(),
        LIVE,
        &super::build::monitor_limits(&granted, &tuned),
        tuned.write_cache_bytes,
    )
    .unwrap();
    let entry = super::build::guest_entry(&granted, Sizes::DEFAULT);

    let monitor = root.path().join(LIVE);
    assert!(
        !monitor.join("pids.max").exists(),
        "the monitor's threads are the engine's"
    );
    assert_eq!(entry.pids_max, 7, "the guest's tenant leaf takes the cap");
}

/// Even on a large host whose memory and disk would admit more than 254
/// sandboxes, admission caps `sandboxes_max` at `afr_firewall::SLOTS` (`RN20`).
#[test]
fn admission_bound_is_capped_at_firewall_egress_slots() {
    const TIB: u64 = 1024 * 1024 * 1024 * 1024;
    let admission = super::bound(
        &tuning(),
        super::Available {
            memory: 4 * TIB,
            disk: 64 * TIB,
        },
    )
    .unwrap();
    assert_eq!(admission.sandboxes_max, u32::from(afr_firewall::SLOTS));
}
