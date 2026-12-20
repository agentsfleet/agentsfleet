#![expect(
    clippy::unwrap_used,
    reason = "test module: a precondition that fails should fail the test loudly"
)]

use std::fs::{self, File};
use std::os::fd::AsRawFd as _;

use super::{GuestNamespace, disable_ipv6, ioctl_result, remove_namespace};

/// A namespace names the path it is bound at and holds the descriptor it
/// was opened by.
#[test]
fn test_a_namespace_names_its_path_and_holds_its_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("netns");
    let file = File::open("/dev/null").unwrap();
    let held = file.as_raw_fd();

    let namespace = GuestNamespace {
        path: path.clone(),
        file,
        removed: false,
    };

    assert_eq!(namespace.path(), path);
    assert_eq!(namespace.fd().as_raw_fd(), held);
    namespace.remove().unwrap();

    // Dropping an unreleased namespace logs and continues when unbind fails.
    let invalid = GuestNamespace {
        path: dir.path().join("n".repeat(300)),
        file: File::open("/dev/null").unwrap(),
        removed: false,
    };
    drop(invalid);
}

/// A namespace that cannot be made never clobbers a pre-existing file and
/// leaves nothing at an uncreated path.
#[test]
fn test_a_namespace_that_cannot_be_made_leaves_nothing_at_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join("netns");
    fs::write(&existing, b"keep").unwrap();

    GuestNamespace::create(&existing).unwrap_err();
    assert_eq!(fs::read(&existing).unwrap(), b"keep");

    let missing = dir.path().join("absent").join("netns");
    GuestNamespace::create(&missing).unwrap_err();
    assert!(!missing.exists());
}

/// A path the kernel cannot read is a refusal that is the kernel's own, and
/// is never taken for a namespace that was not there.
#[test]
fn test_a_path_the_kernel_cannot_read_is_refused_with_its_own_error() {
    let dir = tempfile::tempdir().unwrap();
    let too_long = dir.path().join("n".repeat(300));

    let refused = remove_namespace(&too_long).unwrap_err();

    let cause = std::error::Error::source(&refused)
        .and_then(|source| source.downcast_ref::<std::io::Error>())
        .and_then(std::io::Error::raw_os_error);
    assert_eq!(cause, Some(libc::ENAMETOOLONG));
}

/// A path with nothing at it has nothing to unbind, and is no failure.
#[test]
fn test_a_namespace_already_gone_is_no_failure() {
    let dir = tempfile::tempdir().unwrap();

    remove_namespace(&dir.path().join("netns")).unwrap();
}

/// The tap's IPv6 switch is written where the kernel has one, and a kernel
/// without it is left alone, with no file made in its place.
#[test]
fn test_ipv6_is_switched_off_only_where_the_kernel_has_a_switch() {
    let dir = tempfile::tempdir().unwrap();
    let present = dir.path().join("disable_ipv6");
    let absent = dir.path().join("none");
    fs::write(&present, "0").unwrap();

    disable_ipv6(&present).unwrap();
    disable_ipv6(&absent).unwrap();
    assert!(disable_ipv6(dir.path()).err().is_some());

    assert_eq!(fs::read_to_string(&present).unwrap(), "1");
    assert!(!absent.exists());
}

/// An `ioctl` that answers zero is done; one that answers otherwise is the
/// error the kernel set.
#[test]
fn test_an_ioctl_that_answers_failure_is_the_error_the_kernel_set() {
    // SAFETY: the call takes a descriptor that is open nowhere, so the kernel
    // refuses it and touches no memory of this process.
    let answered = unsafe { libc::ioctl(-1, libc::TUNSETPERSIST, libc::c_ulong::from(1_u8)) };

    let refused = ioctl_result(answered).unwrap_err();

    assert_eq!(refused.raw_os_error(), Some(libc::EBADF));
    ioctl_result(0).unwrap();
}
