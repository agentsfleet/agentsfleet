#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::sync::{Arc, Mutex, PoisonError};

use af_core::id::Uuid7;
use af_wire::runner::{Isolation, SandboxEngine};

use super::{
    AdmissionBound, Capabilities, EgressPlan, Engine, Generation, Granted, Limits, ParkMode,
    ResourceFacts, Sandbox, SandboxSpec, Sweep, Swept,
};
use crate::error::Result;
use crate::network::{Allowlist, Network, NetworkKind};

/// A spec names no network until it is told one, and then names that one,
/// keeping its identifier and grant.
#[test]
fn test_a_spec_is_isolated_until_told_otherwise() {
    let id = Uuid7::parse("0198f0c2-7a3e-7c1d-9b2e-4f6a8c0d1e2f").expect("a v7 identifier");
    let granted = ResourceFacts::ENFORCED
        .grant(SandboxEngine::Firecracker, Limits::DEFAULT)
        .expect("every cap enforced");
    let allowlist = Allowlist::new(Vec::new()).expect("an empty allowlist is an allowlist");
    let isolated = SandboxSpec::new(&id, granted);

    let plan = |generation, network| EgressPlan {
        generation: Generation(generation),
        network,
    };
    let shared = isolated.with_egress(plan(1, Network::Host));
    let allowed = isolated.with_egress(plan(2, Network::Allowed(&allowlist)));

    assert_eq!(isolated.egress, plan(0, Network::Isolated));
    assert_eq!(shared.egress, plan(1, Network::Host));
    assert_eq!(allowed.egress, plan(2, Network::Allowed(&allowlist)));
    assert_eq!(
        (allowed.id, allowed.granted),
        (isolated.id, isolated.granted)
    );
}

/// What the recording engine states and finds.
const CAPABILITIES: Capabilities = Capabilities {
    engine: SandboxEngine::Firecracker,
    isolation: Isolation::HardwareVm,
    parks: &[ParkMode::Stop],
    snapshots: false,
    resources: ResourceFacts::ENFORCED,
};
const SWEPT: Swept = Swept {
    destroyed: 4,
    left: 1,
};

/// An engine that keeps the network kinds it was told and builds nothing.
#[derive(Debug, Default)]
struct Recording {
    assigned: Mutex<Vec<NetworkKind>>,
}

#[async_trait::async_trait]
impl Engine for Recording {
    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    fn grant(&self, limits: Limits) -> Result<Granted> {
        CAPABILITIES.grant(limits)
    }

    fn admission_bound(&self) -> Option<AdmissionBound> {
        None
    }

    fn network_assigned(&self, kind: NetworkKind) {
        self.assigned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(kind);
    }

    async fn prepare(&self, _spec: SandboxSpec<'_>) -> Result<Box<dyn Sandbox>> {
        Err(crate::error::refused("the recording engine builds nothing"))
    }

    async fn sweep(&self, _scope: Sweep<'_>) -> Result<Swept> {
        Ok(SWEPT)
    }
}

/// What a host asks of `engine`, whatever holds it: what it states, then a
/// sweep, after telling it the kind of network assigned.
async fn asked_of(engine: &impl Engine) -> (Capabilities, Swept) {
    engine.network_assigned(NetworkKind::Allowed);
    let swept = engine
        .sweep(Sweep::Leftovers)
        .await
        .expect("the recording engine sweeps");
    (engine.capabilities(), swept)
}

/// A shared engine is the engine it shares: what a host asks of the handle
/// reaches the engine, which states what it is, finds what it sweeps and
/// keeps the network kind it was told.
#[tokio::test]
async fn test_a_shared_engine_answers_every_call_as_the_engine_it_shares() {
    let engine = Arc::new(Recording::default());

    let (stated, swept) = asked_of(&engine).await;

    assert_eq!(stated, CAPABILITIES);
    assert!(!engine.has_browser());
    assert_eq!(swept, SWEPT);
    assert_eq!(
        *engine.assigned.lock().expect("never poisoned"),
        [NetworkKind::Allowed]
    );
}

#[test]
fn sandbox_default_is_virgin_fails_closed() {
    #[derive(Debug)]
    struct StubSandbox;
    #[async_trait::async_trait]
    impl Sandbox for StubSandbox {
        fn id(&self) -> &Uuid7 {
            unreachable!()
        }
        fn environment(&self) -> &super::Environment {
            unreachable!()
        }
        fn granted(&self) -> &Granted {
            unreachable!()
        }
        fn agent(&self) -> &dyn afr_guest_client::GuestAgent {
            unreachable!()
        }
        fn state(&self) -> super::SandboxState {
            unreachable!()
        }
        async fn quiesce(&self) -> Result<super::Quiescence> {
            unreachable!()
        }
        async fn park(self: Box<Self>, _: ParkMode) -> Result<Box<dyn super::Parked>> {
            unreachable!()
        }
        async fn egress(&mut self, _: EgressPlan<'_>) -> Result<()> {
            unreachable!()
        }
        fn snapshots(&self) -> Option<&dyn super::Snapshots> {
            None
        }
        async fn kill(&self) -> super::Killed {
            unreachable!()
        }
        async fn destroy(self: Box<Self>) -> Result<()> {
            unreachable!()
        }
    }
    assert!(!StubSandbox.is_virgin());
}
