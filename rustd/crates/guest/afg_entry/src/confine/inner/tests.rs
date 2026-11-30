#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::io;
use std::os::fd::{AsFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

use rustix::process::{PidfdFlags, getpid, pidfd_open};

use super::{clear, end, enter, init, single_threaded, written};
use crate::confine::error::ErrorKind;

/// Makes a System V segment, semaphore set and queue, and a POSIX queue
/// named `$1` where the queue file system is mounted.
const MAKE: &str = "ipcmk -M 4096 && ipcmk -S 1 && ipcmk -Q && \
     { [ ! -d /dev/mqueue ] || : > \"/dev/mqueue/$1\"; }";
/// Every System V object by its key's line, then every POSIX queue by name.
const HELD: &str = "ipcs -a | grep '^0x'; [ ! -d /dev/mqueue ] || ls -A /dev/mqueue";

/// What `script` says in the namespaces a tenant process joins of `init`,
/// told `name`.
fn inside(init: &OwnedFd, script: &str, name: &str) -> String {
    let init = init.try_clone().unwrap();
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", script, "sh", name]);
    // SAFETY: the child makes one system call on a descriptor opened before
    // the fork, then execs.
    unsafe { shell.pre_exec(move || enter::join(init.as_fd())) };
    let said = shell.output().unwrap();
    assert!(said.status.success(), "{said:?}");
    String::from_utf8(said.stdout).unwrap()
}

/// What a tenant made to talk between its processes goes with its inner
/// environment: an init's System V objects and POSIX queues are seen by its
/// own processes alone, never from outside, and the init a renewal starts
/// next finds none. Making a namespace needs privilege, and a start without
/// it refuses; the kernel lane proves the same inside a microVM.
#[test]
fn a_renewal_leaves_no_ipc_object_a_tenant_made() {
    let root = rustix::process::geteuid().is_root();
    let ours = pidfd_open(getpid(), PidfdFlags::empty()).unwrap();
    let started = init::start(&ours);
    assert_eq!(
        started.is_ok(),
        root,
        "an init needs privilege, and no more"
    );
    let Ok(old) = started else { return };
    let name = format!("afr-inner-{}", std::process::id());
    let outside = Path::new(std::ffi::OsStr::from_bytes(init::MQUEUE.to_bytes())).join(&name);

    inside(&old, MAKE, &name);
    let made = inside(&old, HELD, &name);
    let leaked = outside.exists();
    end(&old).unwrap();
    let fresh = init::start(&ours).unwrap();
    let left = inside(&fresh, HELD, &name);
    end(&fresh).unwrap();

    let _unmade = fs::remove_file(&outside);
    assert_eq!(
        made.lines().filter(|line| line.starts_with("0x")).count(),
        3,
        "{made}"
    );
    assert!(!leaked, "a queue made inside is not one outside");
    assert_eq!(left, "", "the next environment holds nothing of the last");
}

/// A renewal empties the workspace and, beside it, the scratch space and the
/// shared memory a tenant also writes: each keeps its own directory, loses
/// every file, directory and link inside it, and follows no link out, so what
/// a link named survives.
#[test]
fn a_renewal_empties_every_tree_a_tenant_wrote_and_touches_nothing_a_link_named() {
    let outside = tempfile::tempdir().unwrap();
    let kept = outside.path().join("kept");
    fs::write(&kept, b"not the workspace's").unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let root = workspace.path();
    fs::write(root.join("file"), b"tenant").unwrap();
    fs::create_dir_all(root.join("tree/deeper")).unwrap();
    fs::write(root.join("tree/deeper/leaf"), b"tenant").unwrap();
    symlink(&kept, root.join("link")).unwrap();
    symlink(outside.path(), root.join("tree/out")).unwrap();
    fs::write(scratch.path().join("left"), b"tenant").unwrap();

    clear([root, scratch.path()]).unwrap();

    for tree in [root, scratch.path()] {
        assert!(tree.is_dir(), "the tree itself stays");
        assert_eq!(fs::read_dir(tree).unwrap().count(), 0, "{}", tree.display());
    }
    assert_eq!(fs::read(&kept).unwrap(), b"not the workspace's");
    let emptied: Vec<_> = written(Path::new("/workspace")).collect();
    assert_eq!(
        emptied,
        ["/workspace", "/tmp", "/dev/shm"].map(Path::new),
        "what a renewal empties"
    );
}

/// A whole `/proc/<pid>/status`, as the guest agent reads its own before it
/// builds an environment: the parser takes nothing less, and a fragment
/// proves nothing about a process.
const STATUS: &str = "Name:\tagentsfleet-guest\nUmask:\t0022\nState:\tR (running)\n\
Tgid:\t7\nNgid:\t0\nPid:\t7\nPPid:\t1\nTracerPid:\t0\nUid:\t0\t0\t0\t0\n\
Gid:\t0\t0\t0\t0\nFDSize:\t64\nGroups:\t \nNStgid:\t7\nNSpid:\t7\n\
NSpgid:\t1\nNSsid:\t1\nVmPeak:\t    8012 kB\nVmSize:\t    8012 kB\nVmLck:\t       0 kB\n\
VmPin:\t       0 kB\nVmHWM:\t    1652 kB\nVmRSS:\t    1652 kB\nRssAnon:\t     100 kB\n\
RssFile:\t    1552 kB\nRssShmem:\t       0 kB\nVmData:\t     344 kB\nVmStk:\t     132 kB\n\
VmExe:\t      28 kB\nVmLib:\t    1804 kB\nVmPTE:\t      52 kB\nVmSwap:\t       0 kB\n\
Threads:\t1\nSigQ:\t0/32138\nSigPnd:\t0000000000000000\nShdPnd:\t0000000000000000\n\
SigBlk:\t0000000000000000\nSigIgn:\t0000000000000000\nSigCgt:\t0000000000000000\n\
CapInh:\t0000000000000000\nCapPrm:\t000001ffffffffff\nCapEff:\t000001ffffffffff\n\
CapBnd:\t000001ffffffffff\nCapAmb:\t0000000000000000\nCpus_allowed:\t7f\n\
Cpus_allowed_list:\t0-6\nMems_allowed:\t1\nMems_allowed_list:\t0\n\
voluntary_ctxt_switches:\t2\nnonvoluntary_ctxt_switches:\t0\n";

/// What `status` is refused for, when it is.
fn refusal(status: &str) -> Option<&'static str> {
    match single_threaded(status).err()?.kind() {
        ErrorKind::Unusable { detail } => Some(detail),
        ErrorKind::Io { .. } | ErrorKind::System { .. } => None,
    }
}

/// A guest agent builds its environment while it has one thread: the file
/// identity it takes then is the one every later thread inherits.
#[test]
fn a_guest_agent_with_one_thread_builds_an_environment() {
    single_threaded(STATUS).unwrap();
}

/// A second thread would keep user 0's file identity, so a guest agent that
/// has one builds nothing; a status that does not parse proves nothing
/// about its threads and is refused too.
#[test]
fn a_second_thread_or_an_unread_status_builds_no_environment() {
    let two = STATUS.replace("Threads:\t1", "Threads:\t2");

    assert_eq!(
        refusal(&two),
        Some("a second thread exists, so the file identity would miss it")
    );
    assert_eq!(
        refusal("Name:\tx\n"),
        Some("the process status does not parse")
    );
    assert_eq!(refusal(""), Some("the process status does not parse"));
}

/// A fork that failed is told by its own error, whatever number it answered
/// with, and a fork that made a child is told by that child's process.
#[test]
fn a_failed_fork_is_reported_by_the_fork_and_a_child_by_its_process() {
    let refused = || io::Error::from_raw_os_error(libc::EAGAIN);

    for answer in [-1, -4_242, libc::pid_t::MIN, 0] {
        let told = init::born(answer, refused()).unwrap_err();
        assert_eq!(told.raw_os_error(), Some(libc::EAGAIN), "answered {answer}");
    }
    let child = init::born(4_242, refused()).unwrap();
    assert_eq!(child.as_raw_pid(), 4_242);
}
