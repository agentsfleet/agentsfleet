#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
)]

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

use af_guest_wire::GUEST_USER;
use rustix::mount::{UnmountFlags, unmount};

use super::mount_run;

/// A mount a test made, unmounted when the test ends, however it ends.
struct Mounted<'a>(&'a Path);

impl Drop for Mounted<'_> {
    fn drop(&mut self) {
        let _kept = unmount(self.0, UnmountFlags::empty());
    }
}

/// Whether a process running as the guest user can make a file at `path`.
fn tenant_makes(path: &Path) -> bool {
    Command::new("/bin/sh")
        .args(["-c", ": > \"$1\"", "sh"])
        .arg(path)
        .uid(GUEST_USER.0)
        .gid(GUEST_USER.1)
        .status()
        .unwrap()
        .success()
}

/// A tenant process makes no file in `/run`, which the guest agent, as user
/// 0, stages the hosts and resolver files in. Mounting needs privilege, and a
/// run without it is refused before any file system is made; the kernel lane
/// proves the same inside a microVM.
#[test]
fn a_tenant_makes_no_file_in_run_and_the_guest_agent_stages_its_files() {
    let scratch = tempfile::tempdir().unwrap();
    // The guest user reaches the mount point, so a refusal below is `/run`'s.
    fs::set_permissions(scratch.path(), Permissions::from_mode(0o755)).unwrap();
    let open = scratch.path().join("open");
    fs::create_dir(&open).unwrap();
    fs::set_permissions(&open, Permissions::from_mode(0o777)).unwrap();
    let run = scratch.path().join("run");

    if let Err(refused) = mount_run(&run) {
        assert_eq!(
            refused.kind(),
            io::ErrorKind::PermissionDenied,
            "a mount without privilege is refused, nothing more"
        );
        return;
    }
    let _unmounted = Mounted(&run);
    assert!(
        tenant_makes(&open.join("made")),
        "the probe makes a file where the guest user may"
    );
    assert!(
        !tenant_makes(&run.join("planted")),
        "the guest user made a file in /run"
    );
    assert!(!run.join("planted").exists());
    fs::write(run.join("hosts"), b"127.0.0.1 localhost\n").unwrap();
    assert_eq!(
        fs::read(run.join("hosts")).unwrap(),
        b"127.0.0.1 localhost\n",
        "user 0 stages a file there"
    );
    let root = fs::metadata(&run).unwrap();
    assert_eq!((root.uid(), root.mode() & 0o7777), (0, 0o755));
}
