use af_wire::runner::{
    AssignedPolicy, CapabilityReport, Isolation, Kvm, NetworkPolicy, SandboxEngine, SandboxTier,
};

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

/// Every network posture an assignment may name.
const NETWORKS: [NetworkPolicy; 3] = [
    NetworkPolicy::AllowAll,
    NetworkPolicy::DenyAllEgress,
    NetworkPolicy::AllowListEgress,
];

const fn assigned(tier: SandboxTier, network_policy: NetworkPolicy) -> AssignedPolicy<'static> {
    AssignedPolicy {
        durable_tasks_enabled: false,
        decision_model_id: None,
        sandbox_tier: tier,
        network_policy,
        registry_allowlist: Vec::new(),
        worker_count: 1,
    }
}

/// A `firecracker` tier is proven by a Firecracker report behind a hardware
/// virtual machine, under every network posture.
#[test]
fn test_a_tier_names_its_engine() {
    for network in NETWORKS {
        let firecracker = assigned(SandboxTier::Firecracker, network);
        assert_eq!(reconcile(&firecracker, Some(&VM)), Verdict::Healthy);
    }
}

/// A host that has never reported has proved nothing, whatever it was
/// assigned: it reads degraded, in the sentence an operator greps for.
#[test]
fn test_a_host_that_never_reported_is_degraded_and_named() {
    for network in NETWORKS {
        let firecracker = assigned(SandboxTier::Firecracker, network);
        let verdict = reconcile(&firecracker, None);

        assert!(verdict.is_degraded());
        assert_eq!(verdict.reason(), Some("no capability report"));
    }
}
