#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly on a fixture it cannot write"
)]

use std::fs;
use std::path::Path;

use afr_engine::Limits;

use super::RunCgroup;

const LIMITS: Limits = Limits {
    memory_bytes: 268_435_456,
    cpu_millis: 1_500,
    pids: 64,
    disk_bytes: 67_108_864,
};
/// The write cache the engine chose: 128 MiB above the throttle.
const WRITE_CACHE_BYTES: u64 = 134_217_728;

fn read(dir: &Path, file: &str) -> String {
    fs::read_to_string(dir.join(file)).unwrap()
}

/// A cgroup over a plain directory, which takes every write.
fn plain(root: &Path, name: &str) -> (RunCgroup, std::path::PathBuf) {
    let dir = root.join(name);
    fs::create_dir(&dir).unwrap();
    (
        RunCgroup {
            dir: dir.clone(),
            removed: false,
        },
        dir,
    )
}

#[test]
fn test_run_cgroup_writes_every_limit() {
    let root = tempfile::tempdir().unwrap();

    let made = RunCgroup::create(root.path(), "run-1", &LIMITS, WRITE_CACHE_BYTES).unwrap();

    let dir = root.path().join("run-1");
    assert_eq!(read(&dir, "memory.high"), "268435456");
    assert_eq!(read(&dir, "memory.max"), "402653184");
    // pin test: literal is the contract
    assert_eq!(read(&dir, "cpu.max"), "150000 100000");
    assert!(
        !dir.join("pids.max").exists(),
        "the tenant's process count is the guest's to cap, never the monitor's"
    );
    assert!(
        !dir.join("memory.swap.max").exists(),
        "no swap accounting, nothing written"
    );
    assert_eq!(made.procs(), dir.join("sandbox").join("cgroup.procs"));
}

/// The run's cgroup hands its leaf the two controllers its limits are written
/// through and makes that leaf alone: no host cgroup stands for the tenant,
/// whose processes are the guest kernel's.
#[test]
fn test_a_run_cgroup_makes_one_leaf_and_hands_it_the_run_controllers() {
    let root = tempfile::tempdir().unwrap();

    let _made = RunCgroup::create(root.path(), "run-9", &LIMITS, WRITE_CACHE_BYTES).unwrap();

    let dir = root.path().join("run-9");
    assert_eq!(read(&dir, "cgroup.subtree_control"), "+cpu +memory");
    let leaves: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(leaves, ["sandbox"], "the engine's leaf, and no other");
    assert_eq!(
        fs::read_dir(dir.join("sandbox")).unwrap().count(),
        0,
        "the leaf carries no limit of its own"
    );
}

/// Without room above the throttle, the host's cache of a guest's unsaved
/// image writes fills the monitor's cgroup and the kernel kills the monitor
/// at its cap.
#[test]
fn test_the_run_cgroup_caps_its_memory_the_write_cache_above_its_throttle() {
    let root = tempfile::tempdir().unwrap();

    let _made = RunCgroup::create(root.path(), "run-12", &LIMITS, WRITE_CACHE_BYTES).unwrap();

    let dir = root.path().join("run-12");
    let max: u64 = read(&dir, "memory.max").parse().unwrap();
    let high: u64 = read(&dir, "memory.high").parse().unwrap();
    assert_eq!(
        high, LIMITS.memory_bytes,
        "the run's memory is its throttle"
    );
    assert_eq!(max, high + WRITE_CACHE_BYTES);
}

#[test]
fn test_removal_takes_the_leaf_before_the_run_cgroup() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-11");
    fs::create_dir(dir.join("sandbox")).unwrap();

    // A directory with a child cannot go, so the run going at all says its
    // leaf went first.
    made.remove_dirs().unwrap();

    assert!(!dir.exists(), "the leaf, then the run");
}

#[test]
fn test_a_crash_before_the_leaf_leaves_nothing_the_removal_trips_on() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-12");

    made.remove_dirs().unwrap();

    assert!(!dir.exists(), "no leaf, the run goes alone");
}

/// A leaf the kernel refuses to make fails the cgroup with the directory's
/// own refusal, which `create` hands back once it has undone what it made.
#[test]
fn test_a_refused_leaf_fails_the_cgroup_with_the_kernels_reason() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-13");
    // A file where the leaf goes refuses the directory.
    fs::write(dir.join("sandbox"), "").unwrap();

    let refused = made.make_leaf().unwrap_err();

    let cause = std::error::Error::source(&refused)
        .and_then(|source| source.downcast_ref::<std::io::Error>())
        .map(std::io::Error::kind);
    assert_eq!(cause, Some(std::io::ErrorKind::AlreadyExists));
}

/// A cgroup whose limits are refused is not kept: the refusal comes back
/// naming its control file, and what was made is removed or, where the
/// directory will not go, logged for the sweep.
#[test]
fn test_a_cgroup_whose_limit_is_refused_hands_the_refusal_back() {
    let root = tempfile::tempdir().unwrap();
    let capture = af_core::test_util::trace::Capture::install();
    let (made, dir) = plain(root.path(), "run-14");
    fs::create_dir(dir.join("cpu.max")).unwrap();

    let refused = made.configured(&LIMITS, WRITE_CACHE_BYTES).unwrap_err();

    assert!(refused.to_string().contains("cpu.max"), "{refused}");
    assert_eq!(
        capture.only("sandbox_cgroup_left").field("event"),
        Some("sandbox_cgroup_left")
    );
}

#[test]
fn test_swap_is_zeroed_where_the_kernel_accounts_it() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-2");
    fs::write(dir.join("memory.swap.max"), "max").unwrap();

    made.limit(&LIMITS, WRITE_CACHE_BYTES).unwrap();

    assert_eq!(read(&dir, "memory.swap.max"), "0");
}

#[test]
fn test_a_cgroup_under_a_missing_root_is_refused() {
    let root = tempfile::tempdir().unwrap();

    let refused = RunCgroup::create(
        &root.path().join("absent"),
        "run-4",
        &LIMITS,
        WRITE_CACHE_BYTES,
    );

    refused.unwrap_err();
}

#[test]
fn test_a_refused_limit_names_its_control_file() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-5");
    fs::create_dir(dir.join("cpu.max")).unwrap();

    let refused = made.limit(&LIMITS, WRITE_CACHE_BYTES).unwrap_err();

    assert!(refused.to_string().contains("cpu.max"), "{refused}");
}

#[test]
fn test_undo_removes_an_empty_cgroup_and_logs_one_it_cannot() {
    let root = tempfile::tempdir().unwrap();
    let capture = af_core::test_util::trace::Capture::install();
    let (empty, empty_dir) = plain(root.path(), "run-6");
    let (full, full_dir) = plain(root.path(), "run-7");
    fs::write(full_dir.join("memory.max"), "1").unwrap();

    let first = empty.undo(afr_engine::error::refused("first").into());
    let second = full.undo(afr_engine::error::refused("second").into());

    assert!(!empty_dir.exists(), "an empty cgroup is removed");
    assert!(first.to_string().contains("first") && second.to_string().contains("second"));
    assert_eq!(
        capture.only("sandbox_cgroup_left").field("event"),
        Some("sandbox_cgroup_left")
    );
}

#[test]
fn test_kill_writes_one_and_remove_names_the_cgroup_that_stayed() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-8");

    made.kill().unwrap();
    assert_eq!(read(&dir, "cgroup.kill"), "1");
    // Without the kernel the kill lands as a file, so the removal finds a
    // non-empty directory: refused at once, not retried, and named.
    let left = made.remove().unwrap_err();

    assert!(left.to_string().contains("run-8"), "{left}");
    assert!(left.to_string().contains("could not be removed"), "{left}");
}

#[test]
fn test_run_cgroup_rejects_traversal_names_and_clamps_small_cpu_quota() {
    let root = tempfile::tempdir().unwrap();
    for bad in ["", ".", "..", "a/b", "/abs"] {
        assert!(
            RunCgroup::create(root.path(), bad, &LIMITS, WRITE_CACHE_BYTES).is_err(),
            "must reject invalid cgroup name {bad:?}"
        );
    }
    let tiny = Limits {
        cpu_millis: 1,
        ..LIMITS
    };
    let _made = RunCgroup::create(root.path(), "run-tiny", &tiny, WRITE_CACHE_BYTES).unwrap();
    assert_eq!(
        read(&root.path().join("run-tiny"), "cpu.max"),
        "1000 100000"
    );
}
