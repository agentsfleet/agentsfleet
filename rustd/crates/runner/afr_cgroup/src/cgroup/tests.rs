#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly on a fixture it cannot write"
)]

use std::fs;
use std::path::Path;

use afr_engine::Limits;

use super::{Room, RunCgroup};

const LIMITS: Limits = Limits {
    memory_bytes: 268_435_456,
    cpu_millis: 1_500,
    pids: 64,
    disk_bytes: 67_108_864,
};
/// The room the engine chose: 32 MiB kept for its own processes, and
/// 128 MiB of write cache above the throttle.
const ROOM: Room = Room {
    reserve_bytes: 33_554_432,
    write_cache_bytes: 134_217_728,
};

fn read(dir: &Path, file: &str) -> String {
    fs::read_to_string(dir.join(file)).unwrap()
}

/// A cgroup over a plain directory, which takes every write.
fn plain(root: &Path, name: &str) -> (RunCgroup, std::path::PathBuf) {
    let dir = root.join(name);
    fs::create_dir(&dir).unwrap();
    (RunCgroup { dir: dir.clone() }, dir)
}

#[test]
fn test_run_cgroup_writes_every_limit() {
    let root = tempfile::tempdir().unwrap();

    let made = RunCgroup::create(root.path(), "run-1", &LIMITS, ROOM).unwrap();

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

#[test]
fn test_a_run_cgroup_splits_into_a_sandbox_leaf_and_a_smaller_tenant_leaf() {
    let root = tempfile::tempdir().unwrap();

    RunCgroup::create(root.path(), "run-9", &LIMITS, ROOM).unwrap();

    let dir = root.path().join("run-9");
    assert_eq!(
        read(&dir, "cgroup.subtree_control"),
        "+cpu +io +memory +pids"
    );
    assert!(dir.join("sandbox").is_dir(), "the engine's leaf");
    let tenant = dir.join("tenant");
    assert_eq!(
        read(&tenant, "memory.max"),
        (LIMITS.memory_bytes - ROOM.reserve_bytes).to_string(),
        "the tenant runs out before the sandbox"
    );
}

/// Without a throttle, a tenant writing past its disk fills its leaf with
/// pages still being written back and is killed before it reads `ENOSPC`.
#[test]
fn test_the_tenant_leaf_throttles_an_eighth_below_its_limit() {
    let root = tempfile::tempdir().unwrap();

    RunCgroup::create(root.path(), "run-11", &LIMITS, ROOM).unwrap();

    let tenant = root.path().join("run-11/tenant");
    let limit = LIMITS.memory_bytes - ROOM.reserve_bytes;
    assert_eq!(
        read(&tenant, "memory.high"),
        (limit - limit / 8).to_string()
    );
}

/// Without room above the throttle, the host's cache of a guest's unsaved
/// image writes fills the monitor's cgroup and the kernel kills the monitor
/// at its cap.
#[test]
fn test_the_run_cgroup_caps_its_memory_the_write_cache_above_its_throttle() {
    let root = tempfile::tempdir().unwrap();

    RunCgroup::create(root.path(), "run-12", &LIMITS, ROOM).unwrap();

    let dir = root.path().join("run-12");
    let max: u64 = read(&dir, "memory.max").parse().unwrap();
    let high: u64 = read(&dir, "memory.high").parse().unwrap();
    assert_eq!(
        high, LIMITS.memory_bytes,
        "the run's memory is its throttle"
    );
    assert_eq!(max, high + ROOM.write_cache_bytes);
}

#[test]
fn test_a_limit_below_the_reserve_leaves_the_tenant_nothing_rather_than_wrapping() {
    let root = tempfile::tempdir().unwrap();
    let tiny = Limits {
        memory_bytes: 1_024,
        ..LIMITS
    };

    RunCgroup::create(root.path(), "run-10", &tiny, ROOM).unwrap();

    let tenant = root.path().join("run-10/tenant");
    assert_eq!(read(&tenant, "memory.max"), "0");
    assert_eq!(read(&tenant, "memory.high"), "0");
}

#[test]
fn test_removal_takes_both_leaves_before_the_run_cgroup() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-11");
    fs::create_dir(dir.join("sandbox")).unwrap();
    fs::create_dir(dir.join("tenant")).unwrap();

    // A directory with children cannot go, so the run going at all says
    // its leaves went first.
    made.remove_dirs().unwrap();

    assert!(!dir.exists(), "leaves, then the run");
}

#[test]
fn test_a_crash_before_the_split_leaves_nothing_the_removal_trips_on() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-12");

    made.remove_dirs().unwrap();

    assert!(!dir.exists(), "no leaves, the run goes alone");
}

/// A split refused after it made the sandbox leaf, as `create` undoes it:
/// the leaf goes with the refusal, so no half-split cgroup is left behind.
#[test]
fn test_a_split_refused_midway_is_undone_with_the_leaf_it_made() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-13");
    // A file where the tenant leaf goes: the sandbox leaf is made, then the
    // tenant leaf is refused.
    fs::write(dir.join("tenant"), "").unwrap();

    let refused = made.split(&LIMITS, ROOM).unwrap_err();
    let midway = dir.join("sandbox").is_dir();
    let handed_back = made.undo(refused);

    assert!(midway, "the split got as far as the sandbox leaf");
    assert!(
        !dir.join("sandbox").exists(),
        "the leaf the split made is removed: {handed_back}"
    );
}

#[test]
fn test_swap_is_zeroed_where_the_kernel_accounts_it() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-2");
    fs::write(dir.join("memory.swap.max"), "max").unwrap();

    made.limit(&LIMITS, ROOM).unwrap();

    assert_eq!(read(&dir, "memory.swap.max"), "0");
}

#[test]
fn test_a_cgroup_under_a_missing_root_is_refused() {
    let root = tempfile::tempdir().unwrap();

    let refused = RunCgroup::create(&root.path().join("absent"), "run-4", &LIMITS, ROOM);

    refused.unwrap_err();
}

#[test]
fn test_a_refused_limit_names_its_control_file() {
    let root = tempfile::tempdir().unwrap();
    let (made, dir) = plain(root.path(), "run-5");
    fs::create_dir(dir.join("cpu.max")).unwrap();

    let refused = made.limit(&LIMITS, ROOM).unwrap_err();

    assert!(refused.to_string().contains("cpu.max"), "{refused}");
}

#[test]
fn test_undo_removes_an_empty_cgroup_and_logs_one_it_cannot() {
    let root = tempfile::tempdir().unwrap();
    let capture = af_core::test_util::trace::Capture::install();
    let (empty, empty_dir) = plain(root.path(), "run-6");
    let (full, full_dir) = plain(root.path(), "run-7");
    fs::write(full_dir.join("memory.max"), "1").unwrap();

    let first = empty.undo(afr_engine::error::unconfined("first").into());
    let second = full.undo(afr_engine::error::unconfined("second").into());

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
