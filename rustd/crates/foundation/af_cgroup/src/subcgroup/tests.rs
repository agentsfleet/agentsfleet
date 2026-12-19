#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for production code"
)]

use std::fs;
use std::thread;
use std::time::Duration;

use super::{SubCgroup, is_populated};
use crate::{CGROUP_EVENTS, CGROUP_KILL, CGROUP_PROCS};

#[test]
fn subcgroup_kill_waits_for_populated_zero_and_removes_directory() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("proc-7");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(CGROUP_PROCS), "1234\n").unwrap();
    fs::write(dir.join(CGROUP_EVENTS), "populated 1\nfrozen 0\n").unwrap();
    fs::write(dir.join(CGROUP_KILL), "").unwrap();

    let sub = SubCgroup::opened(dir.clone(), "proc-7").unwrap();
    assert_eq!(sub.name(), "proc-7");
    assert!(sub.is_populated().unwrap());

    let events_path = dir.join(CGROUP_EVENTS);
    let kill_path = dir.join(CGROUP_KILL);
    let clearer = thread::spawn(move || {
        for _ in 0..100 {
            if fs::read_to_string(&kill_path).ok().as_deref() == Some("1") {
                fs::write(&events_path, "populated 0\nfrozen 0\n").unwrap();
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
    });

    sub.kill_and_wait().unwrap();
    clearer.join().unwrap();
    assert!(!sub.is_populated().unwrap());

    // Remove plain mock control files before removing the directory on non-cgroupfs.
    fs::remove_file(dir.join(CGROUP_PROCS)).unwrap();
    fs::remove_file(dir.join(CGROUP_EVENTS)).unwrap();
    fs::remove_file(dir.join(CGROUP_KILL)).unwrap();
    sub.remove().unwrap();
    assert!(!dir.exists());
}

#[test]
fn is_populated_distinguishes_populated_empty_and_missing_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(CGROUP_EVENTS);

    fs::write(&path, "populated 1\nfrozen 0\n").unwrap();
    let file = fs::File::open(&path).unwrap();
    assert_eq!(is_populated(&file).unwrap(), Some(true));

    fs::write(&path, "populated 0\nfrozen 0\n").unwrap();
    assert_eq!(is_populated(&file).unwrap(), Some(false));

    fs::write(&path, "frozen 0\n").unwrap();
    assert_eq!(is_populated(&file).unwrap(), None);
}

#[test]
fn subcgroup_create_refuses_non_component_names() {
    let parent = tempfile::tempdir().unwrap();
    for bad in [
        "",
        ".",
        "..",
        "../escape",
        "a/b",
        "proc-1/",
        "a\\b",
        "/abs",
        "a\0b",
    ] {
        assert!(
            SubCgroup::create(parent.path(), bad).is_err(),
            "accepted invalid name {bad:?}"
        );
    }
}
