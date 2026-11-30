//! The KVM host the suites that start a runner build their sandboxes on.
//!
//! A runner's sandboxes are Firecracker microVMs, so these suites run where
//! one boots: root, a usable `/dev/kvm`, and the toolbox image and guest
//! artifacts the build made (`make test-integration-kvm`). A host without them
//! fails the suite naming what is missing; it never skips.

use afr_engine_firecracker::test_util::{KvmHost, boot_host};

/// A Firecracker engine booted as a runner host boots it.
///
/// # Panics
/// When the host lacks a prerequisite, or the boot refuses it.
#[expect(
    clippy::panic,
    reason = "a suite that needs a KVM host fails loudly on any other"
)]
pub(crate) fn boot() -> KvmHost {
    boot_host().unwrap_or_else(|gap| {
        panic!(
            "this suite runs on a KVM host (root, /dev/kvm, AFR_TOOLBOX_IMAGE, AFR_GUEST_KERNEL, AFR_GUEST_INITRD): {gap}"
        )
    })
}
