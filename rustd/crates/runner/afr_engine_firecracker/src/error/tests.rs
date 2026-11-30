//! What each refusal says, and which of them read across the seam as a
//! missing mechanism.

use std::path::PathBuf;

use af_wire::runner::Kvm;
use afr_engine::Resource;

use super::{MECHANISM_KVM, bound_reached, image_held, kvm_refused};

/// A KVM device a microVM cannot open is the seam's missing `kvm`, and the
/// sentence says what the probe read.
#[test]
fn a_refused_kvm_device_reads_as_the_missing_mechanism_and_says_what_the_probe_read() {
    let readings = [
        (
            Kvm::Usable,
            "this host cannot run a microVM: kvm is usable, and opens",
        ),
        (
            Kvm::Denied,
            "this host cannot run a microVM: kvm is denied, present and opening it was refused",
        ),
        (
            Kvm::Absent,
            "this host cannot run a microVM: kvm is absent, missing: the host has no /dev/kvm",
        ),
    ];

    for (kvm, sentence) in readings {
        let refused = kvm_refused(kvm);

        assert_eq!(refused.missing_mechanism(), Some(MECHANISM_KVM), "{kvm:?}");
        assert_eq!(refused.detail(), sentence);
    }
}

/// A refusal that is not the KVM device is the host's own failure: no
/// mechanism is missing, whatever the host's capability report says.
#[test]
fn a_refusal_that_is_not_the_kvm_device_names_no_missing_mechanism() {
    let held = image_held(PathBuf::from("/runs/one/workspace.img"));
    let full = bound_reached(Resource::Disk, 3);

    assert_eq!(held.missing_mechanism(), None);
    assert_eq!(
        held.detail(),
        "the workspace image /runs/one/workspace.img is locked by a running microVM"
    );
    assert_eq!(full.missing_mechanism(), None);
    assert_eq!(
        full.detail(),
        "this host's disk admits 3 microVMs at once, and that many are built"
    );
}

/// The failures only a Linux host raises each say what happened, and the
/// one that has a cause carries it beneath its own sentence.
#[cfg(target_os = "linux")]
#[test]
#[expect(clippy::unwrap_used, reason = "test setup and assertions")]
fn a_booting_failure_says_what_happened_and_carries_its_cause() {
    use std::error::Error as _;
    use std::os::unix::process::ExitStatusExt as _;
    use std::time::Duration;

    use super::{exited, jails_held, not_ready, unrendered};

    let status = std::process::ExitStatus::from_raw(1 << 8);
    let silent = std::io::Error::from(std::io::ErrorKind::TimedOut).into();
    let unwritable = serde_json::from_str::<u8>("x").unwrap_err();

    let failures = [
        (
            jails_held(4),
            "every one of the 4 jail users of this host is held by a microVM",
        ),
        (
            exited(status),
            "the microVM's monitor exited before its guest answered: exit status: 1",
        ),
        (
            not_ready(Duration::from_secs(4))(silent),
            "the guest's agent did not answer within 4s",
        ),
        (
            unrendered(unwritable),
            "the microVM's configuration would not render",
        ),
    ];

    for (failure, sentence) in failures {
        assert_eq!(failure.detail(), sentence);
        assert_eq!(failure.missing_mechanism(), None, "{sentence}");
        if let Some(cause) = failure.source() {
            assert_ne!(cause.to_string(), failure.to_string(), "{sentence}");
        }
    }
}
