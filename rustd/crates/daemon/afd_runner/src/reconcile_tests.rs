use af_wire::runner::{CapabilityReport, Isolation, Kvm, SandboxEngine};

use super::{Verdict, reconcile};

/// A Firecracker host behind a hardware virtual machine.
const VM: CapabilityReport<'static> = CapabilityReport {
    durable_tasks_v1: true,
    build_id: None,
    engine: SandboxEngine::Firecracker,
    isolation: Isolation::HardwareVm,
    kvm: Kvm::Usable,
    sandboxes_max: None,
};

/// A host that has reported what it runs may take work.
#[test]
fn test_a_host_that_reported_is_healthy() {
    let verdict = reconcile(Some(&VM));

    assert_eq!(verdict, Verdict::Healthy);
    assert_eq!(verdict.reason(), None);
}

/// A host that has never reported has proved nothing: it reads degraded, in
/// the sentence an operator greps for.
#[test]
fn test_a_host_that_never_reported_is_degraded_and_named() {
    let verdict = reconcile(None);

    assert!(verdict.is_degraded());
    assert_eq!(verdict.reason(), Some("no capability report"));
}
