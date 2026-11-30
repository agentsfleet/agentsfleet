#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]
//! The last steps of a boot: the jailer started in its cgroup, and the guest
//! agent waited for.

use std::fs::{self, File};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::Duration;

use tokio::net::UnixListener;
use tokio::process::{Child, Command};

use super::{join_cgroup, ready, spawn};
use crate::engine::prepare_tests::{ID, config};
use crate::jail::Layout;

/// The monitor stands in for the jailer's child: a process that stays.
fn staying() -> Child {
    Command::new("sleep")
        .arg("60")
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

/// A layout whose jail has its socket's directory made, and who owns it. Its
/// names are short, since a socket's path is no longer than the kernel's
/// `SUN_LEN`.
fn jail(root: &Path) -> (Layout, u32) {
    let layout = Layout::new(&root.join("r"), "a", Path::new("/x/fc"));
    let (directory, _name) = layout.socket();
    fs::create_dir_all(directory).unwrap();
    let owner = directory.metadata().unwrap().uid();
    (layout, owner)
}

/// The jailer starts with only what it is given, and in the cgroup its
/// monitor is born in: its first act, before it runs, is to write itself
/// into `cgroup.procs`.
#[tokio::test]
async fn the_jailer_is_born_in_its_cgroup_and_runs_with_an_empty_environment() {
    let dir = tempfile::tempdir().unwrap();
    let procs = dir.path().join("cgroup.procs");
    fs::write(&procs, "").unwrap();
    let report = dir.path().join("environment");
    // Set in this process by cargo, so a monitor that inherited it would say so.
    let script = format!(
        "echo \"${{CARGO_MANIFEST_DIR-unset}}\" > {}",
        report.display()
    );

    let mut child = spawn(
        Path::new("/bin/sh"),
        vec!["-c".into(), script.into()],
        &procs,
        ID,
    )
    .unwrap();
    let status = child.wait().await.unwrap();

    assert!(status.success(), "{status}");
    assert_eq!(fs::read_to_string(&procs).unwrap(), "0");
    assert_eq!(fs::read_to_string(&report).unwrap(), "unset\n");
}

/// A jailer that cannot be started is the operating system's refusal, and
/// the cgroup's file is never opened for a process that does not exist; a
/// file that cannot be opened to join is the cgroup's.
#[tokio::test]
async fn a_jailer_or_a_cgroup_that_will_not_open_refuses_the_boot() {
    let dir = tempfile::tempdir().unwrap();
    let procs = dir.path().join("cgroup.procs");
    fs::write(&procs, "").unwrap();

    let absent = spawn(&dir.path().join("jailer"), Vec::new(), &procs, ID).unwrap_err();
    let unjoinable = spawn(
        Path::new("/bin/sh"),
        Vec::new(),
        &dir.path().join("none"),
        ID,
    )
    .unwrap_err();

    assert_eq!(absent.detail(), "an input/output call failed");
    assert!(
        unjoinable.detail().contains("cgroup.procs"),
        "{}",
        unjoinable.detail()
    );
}

/// A process joins its cgroup by writing the placeholder for itself, and a
/// file the process cannot write is the error it is refused with.
#[test]
fn joining_a_cgroup_writes_the_placeholder_for_the_process_itself() {
    let dir = tempfile::tempdir().unwrap();
    let procs = dir.path().join("cgroup.procs");
    fs::write(&procs, "").unwrap();
    let writable = fs::OpenOptions::new().write(true).open(&procs).unwrap();
    let read_only = File::open(&procs).unwrap();

    join_cgroup(&writable).unwrap();
    let refused = join_cgroup(&read_only).unwrap_err();

    assert_eq!(fs::read_to_string(&procs).unwrap(), "0");
    assert_eq!(refused.raw_os_error(), Some(libc::EBADF));
}

/// A monitor that ends before its guest answers is refused with how it
/// ended, not waited on.
#[tokio::test]
async fn a_monitor_that_exits_before_its_guest_answers_is_refused_with_how_it_ended() {
    let dir = tempfile::tempdir().unwrap();
    let (layout, owner) = jail(dir.path());
    let mut config = config(dir.path(), "/usr/bin/true");
    config.tuning.ready_timeout = Duration::from_secs(30);
    let mut child = Command::new("/usr/bin/false").spawn().unwrap();

    let refused = ready(&mut child, &layout, (owner, owner), &config)
        .await
        .err()
        .unwrap();

    assert_eq!(
        refused.detail(),
        "the microVM's monitor exited before its guest answered: exit status: 1"
    );
}

/// A socket the jail's user does not own is no guest's: the dial is refused
/// at once, and the boot says its guest agent was not reached, with why.
#[tokio::test]
async fn a_monitor_socket_of_another_user_is_refused_as_a_guest_that_did_not_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (layout, owner) = jail(dir.path());
    let (directory, name) = layout.socket();
    let _monitor = UnixListener::bind(directory.join(name)).unwrap();
    let mut config = config(dir.path(), "/usr/bin/true");
    config.tuning.ready_timeout = Duration::from_secs(30);
    let mut child = staying();

    let refused = ready(&mut child, &layout, (owner + 1, owner + 1), &config)
        .await
        .err()
        .unwrap();

    assert_eq!(
        refused.detail(),
        "the guest's agent did not answer within 30s"
    );
    let mut chain = Vec::new();
    let mut next = std::error::Error::source(&refused);
    while let Some(cause) = next {
        chain.push(cause.to_string());
        next = cause.source();
    }
    assert!(
        chain
            .iter()
            .any(|cause| cause.contains("not a socket its monitor's user owns")),
        "{chain:?}"
    );
}

/// A guest whose monitor accepts the dial and never answers is waited for
/// the ready timeout, no longer, and then refused as not ready.
#[tokio::test]
async fn a_guest_that_never_answers_is_refused_when_the_ready_timeout_is_up() {
    let dir = tempfile::tempdir().unwrap();
    let (layout, owner) = jail(dir.path());
    let (directory, name) = layout.socket();
    let monitor = UnixListener::bind(directory.join(name)).unwrap();
    let silent = tokio::spawn(async move {
        let _held = monitor.accept().await;
        std::future::pending::<()>().await;
    });
    let mut config = config(dir.path(), "/usr/bin/true");
    config.tuning.ready_timeout = Duration::from_millis(100);
    let mut child = staying();

    let refused = ready(&mut child, &layout, (owner, owner), &config)
        .await
        .err()
        .unwrap();

    silent.abort();
    assert_eq!(
        refused.detail(),
        "the guest's agent did not answer within 100ms"
    );
}
