#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::path::Path;

use af_cgroup::{CGROUP_PROCS, MEMORY_EVENTS, PIDS_EVENTS, PIDS_MAX, SUBTREE_CONTROL};
use rustix::mount::{MountFlags, UnmountFlags, unmount};
use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

use super::{
    BROWSER_SANDBOX_MOUNT_FLAGS, Mount, bind_browser_sandbox, bind_names, leaf, mounts, reap_until,
    tenant,
};
use crate::forked::in_child;

/// The leaf every tenant process is placed in sits under the guest's cgroup
/// root, which hands it the memory and pids controllers; its process cap is
/// the one the entry was told, and the guest agent takes it as its tenant from
/// the three files the kernel publishes there and the freezer's two.
#[test]
fn every_tenant_process_is_placed_in_a_leaf_whose_memory_is_counted_and_processes_capped() {
    let root = tempfile::tempdir().unwrap();

    let made = leaf(root.path(), 37).unwrap();

    assert_eq!(made, root.path().join("tenant"));
    assert!(made.is_dir(), "the leaf is made");
    assert_eq!(
        fs::read_to_string(root.path().join(SUBTREE_CONTROL)).unwrap(),
        "+memory +pids"
    );
    assert_eq!(
        fs::read_to_string(made.join(PIDS_MAX)).unwrap(),
        "37",
        "the tenant leaf holds the run's process cap"
    );
    assert_eq!(
        fs::read_to_string(made.join(SUBTREE_CONTROL)).unwrap(),
        "+memory +pids",
        "the tenant leaf delegates controllers to per-process sub-cgroups"
    );
    fs::write(made.join(CGROUP_PROCS), "").unwrap();
    fs::write(made.join(MEMORY_EVENTS), "oom 0\noom_kill 0\n").unwrap();
    fs::write(made.join(PIDS_EVENTS), "max 0\n").unwrap();
    // The two files the kernel publishes for the leaf's freezer, which the
    // guest agent freezes it through for a save's quiesce pause.
    fs::write(made.join("cgroup.freeze"), "0").unwrap();
    fs::write(made.join("cgroup.events"), "populated 0\nfrozen 0\n").unwrap();
    tenant(&made).unwrap();
}

/// A bind mount a test made, unmounted when the test ends, however it ends.
struct Bound<'a>(&'a Path);

impl Drop for Bound<'_> {
    fn drop(&mut self) {
        let _kept = unmount(self.0, UnmountFlags::empty());
    }
}

/// The names drive as the plan writes it: a hosts file, a NUL, a resolver
/// file, then padding to the drive's size.
const DRIVE: &[u8] = b"127.0.0.1 localhost\n\0nameserver 10.0.0.1\n\0\0\0\0";

/// What `path` holds, as text.
fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

/// Each file system is mounted after the one it sits in, with the flags that
/// keep a tenant from running what it did not bring, and the guest's shared
/// memory is the size the plan gave it.
#[test]
fn the_guest_mounts_each_file_system_after_the_one_it_sits_in_and_sizes_shared_memory_by_the_plan()
{
    let quiet = MountFlags::NOSUID | MountFlags::NODEV;
    let table = |source, target, kind, flags, data: Option<&str>| Mount {
        source,
        target,
        kind,
        flags,
        data: data.map(str::to_owned),
    };

    assert_eq!(
        mounts(4096),
        [
            table("proc", "/proc", "proc", quiet | MountFlags::NOEXEC, None),
            table("sysfs", "/sys", "sysfs", quiet | MountFlags::NOEXEC, None),
            table(
                "cgroup2",
                "/sys/fs/cgroup",
                "cgroup2",
                quiet | MountFlags::NOEXEC,
                None
            ),
            table(
                "devtmpfs",
                "/dev",
                "devtmpfs",
                MountFlags::NOSUID | MountFlags::NOEXEC,
                None,
            ),
            table(
                "devpts",
                "/dev/pts",
                "devpts",
                quiet | MountFlags::NOEXEC,
                None
            ),
            table(
                "/dev/vda",
                "/toolbox",
                "erofs",
                MountFlags::RDONLY | MountFlags::NODEV | MountFlags::NOSUID,
                None
            ),
            table("/dev/vdb", "/disk", "ext4", quiet, None),
            table(
                "tmpfs",
                "/dev/shm",
                "tmpfs",
                quiet | MountFlags::NOEXEC,
                Some("size=4096,mode=1777")
            ),
        ]
    );
}

/// The names drive splits at its first NUL, and what follows the second ends
/// the resolver file: each is written where the plan names it. A path the
/// toolbox has no file at is written and left unbound.
#[test]
fn a_names_drive_is_split_at_its_first_nul_and_each_file_is_written_where_the_plan_names_it() {
    let scratch = tempfile::tempdir().unwrap();
    let drive = scratch.path().join("vdc");
    let (hosts, resolver) = (scratch.path().join("hosts"), scratch.path().join("resolv"));
    let absent = scratch.path().join("absent");
    fs::write(&drive, DRIVE).unwrap();

    bind_names(&drive, [(&hosts, &absent), (&resolver, &absent)]).unwrap();

    assert_eq!(text(&hosts), "127.0.0.1 localhost\n");
    assert_eq!(text(&resolver), "nameserver 10.0.0.1\n");
    assert!(
        !absent.exists(),
        "nothing is made where the toolbox has no file"
    );
}

/// A plan with no names drive writes and binds nothing; a drive that holds
/// one file leaves the resolver file empty; one that cannot be read, or whose
/// files cannot be written, fails with the operating system's reason.
#[test]
fn a_plan_with_no_names_drive_binds_nothing_and_a_drive_that_fails_to_read_or_write_says_why() {
    let scratch = tempfile::tempdir().unwrap();
    let (hosts, resolver) = (scratch.path().join("hosts"), scratch.path().join("resolv"));
    let named = [
        (hosts.as_path(), hosts.as_path()),
        (resolver.as_path(), hosts.as_path()),
    ];
    let reason = |failure: &crate::error::Error| {
        std::error::Error::source(failure)
            .and_then(|cause| cause.downcast_ref::<io::Error>())
            .map(io::Error::kind)
    };

    bind_names(&scratch.path().join("none"), named).unwrap();
    assert!(!hosts.exists() && !resolver.exists());

    let alone = scratch.path().join("alone");
    fs::write(&alone, b"only hosts\0\0\0").unwrap();
    let apart = [
        (hosts.as_path(), Path::new("/absent")),
        (resolver.as_path(), Path::new("/absent")),
    ];
    bind_names(&alone, apart).unwrap();
    assert_eq!(text(&hosts), "only hosts");
    assert_eq!(text(&resolver), "");

    let unreadable = bind_names(scratch.path(), apart).unwrap_err();
    assert_eq!(reason(&unreadable), Some(io::ErrorKind::IsADirectory));
    let nowhere = scratch.path().join("no/such/directory/hosts");
    let unwritable = bind_names(&alone, [(&nowhere, &nowhere), (&resolver, &nowhere)]).unwrap_err();
    assert_eq!(reason(&unwritable), Some(io::ErrorKind::NotFound));
}

/// A file the toolbox has is covered by the names drive's: reading it gives
/// the plan's text. Binding needs privilege, and a run without it is refused
/// for that and nothing more.
#[test]
fn a_names_drive_file_covers_the_toolbox_file_it_is_bound_over() {
    let scratch = tempfile::tempdir().unwrap();
    let drive = scratch.path().join("vdc");
    let (hosts, resolver) = (scratch.path().join("hosts"), scratch.path().join("resolv"));
    let (toolbox_hosts, toolbox_resolver) = (
        scratch.path().join("etc-hosts"),
        scratch.path().join("etc-resolv"),
    );
    for toolbox in [&toolbox_hosts, &toolbox_resolver] {
        fs::write(toolbox, "the toolbox's\n").unwrap();
    }
    fs::write(&drive, DRIVE).unwrap();

    let bound = bind_names(
        &drive,
        [(&hosts, &toolbox_hosts), (&resolver, &toolbox_resolver)],
    );

    let Err(refused) = bound else {
        let _hosts = Bound(&toolbox_hosts);
        let _resolver = Bound(&toolbox_resolver);
        assert_eq!(text(&toolbox_hosts), "127.0.0.1 localhost\n");
        assert_eq!(text(&toolbox_resolver), "nameserver 10.0.0.1\n");
        return;
    };
    let cause = std::error::Error::source(&refused)
        .and_then(|cause| cause.downcast_ref::<io::Error>())
        .map(io::Error::kind);
    assert_eq!(
        cause,
        Some(io::ErrorKind::PermissionDenied),
        "a bind without privilege is refused, nothing more"
    );
    assert_eq!(
        text(&toolbox_hosts),
        "the toolbox's\n",
        "a refusal leaves the toolbox's file"
    );
}

/// A child process of its own that ends at once, or, given `waits_on`, once
/// that pipe's read end has no writer left: it closes every `inherited` end
/// first, or it would hold a pipe open for the processes that wait on it.
fn child_ending(waits_on: Option<&OwnedFd>, inherited: &[&OwnedFd]) -> libc::pid_t {
    // SAFETY: the child makes system calls only, then ends at once.
    let child = unsafe { libc::fork() };
    if child == 0 {
        for end in inherited {
            // SAFETY: closes a descriptor this child holds and nothing else uses.
            unsafe { libc::close(end.as_raw_fd()) };
        }
        if let Some(read) = waits_on {
            let mut waited = 0_u8;
            // SAFETY: reads at most one byte into a live one-byte buffer.
            unsafe { libc::read(read.as_raw_fd(), (&raw mut waited).cast(), 1) };
        }
        // SAFETY: `_exit` ends the child at once, as a forked one must.
        unsafe { libc::_exit(0) };
    }
    child
}

/// The guest's first process reaps every orphan the kernel hands it on the
/// way to its agent's end, and stops there with a process of the tenant's
/// still running; with no child left to wait on it stops at once.
#[test]
fn init_reaps_the_orphans_that_end_before_its_agent_and_stops_when_it_has_no_child_left() {
    let reaped = in_child(|| {
        // A wait that never ends is this child's failure, not a hang.
        // SAFETY: arms the alarm that ends this child; no memory is touched.
        unsafe { libc::alarm(10) };
        let pipe = || {
            let mut ends = [0; 2];
            // SAFETY: the array holds the two descriptors the call writes.
            assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
            // SAFETY: the descriptor is open and nothing else owns it.
            let read = unsafe { OwnedFd::from_raw_fd(ends[0]) };
            // SAFETY: as above.
            let write = unsafe { OwnedFd::from_raw_fd(ends[1]) };
            (read, write)
        };
        let (agent_read, agent_write) = pipe();
        let (tenant_read, tenant_write) = pipe();
        let writers = [&agent_write, &tenant_write];
        let orphan = child_ending(None, &writers);
        let agent = child_ending(Some(&agent_read), &writers);
        let tenant = child_ending(Some(&tenant_read), &writers);
        // The orphan has ended and is not yet reaped when the agent is let
        // end, so both wait to be reaped and the orphan, the older, is first.
        let orphan_pid = Pid::from_raw(orphan).unwrap();
        waitid(
            WaitId::Pid(orphan_pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        )
        .unwrap();
        drop(agent_write);

        reap_until(agent);

        let (mut status, mut ended) = (0, [0; 2]);
        // SAFETY: `status` is a live integer the call writes for its duration.
        ended[0] = unsafe { libc::waitpid(orphan, &raw mut status, libc::WNOHANG) };
        let orphan_gone = io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD);
        // SAFETY: as above.
        ended[1] = unsafe { libc::waitpid(tenant, &raw mut status, libc::WNOHANG) };
        drop(tenant_write);
        reap_until(tenant);
        // Nothing is left to wait for.
        reap_until(agent);
        ended == [-1, 0] && orphan_gone
    });

    assert!(reaped);
}

/// The browser sandbox helper's bind-remount flags clear `NOSUID` while keeping
/// `BIND | RDONLY | NODEV`, and absent paths or symlinks are skipped untouched.
#[test]
fn browser_sandbox_bind_clears_nosuid_and_skips_absent_or_symlink() {
    assert!(BROWSER_SANDBOX_MOUNT_FLAGS.contains(MountFlags::BIND));
    assert!(BROWSER_SANDBOX_MOUNT_FLAGS.contains(MountFlags::RDONLY));
    assert!(BROWSER_SANDBOX_MOUNT_FLAGS.contains(MountFlags::NODEV));
    assert!(!BROWSER_SANDBOX_MOUNT_FLAGS.contains(MountFlags::NOSUID));

    let scratch = tempfile::tempdir().unwrap();
    bind_browser_sandbox(&scratch.path().join("absent")).unwrap();
    let real = scratch.path().join("real");
    let link = scratch.path().join("link");
    fs::write(&real, b"helper").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    bind_browser_sandbox(&link).unwrap();
}
