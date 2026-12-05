#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use af_wire::runner::SandboxEngine;

use super::{SnapshotFormat, SnapshotRef};
use crate::engine::{Environment, Root, fresh_sandbox_id};
use crate::error::SnapshotRefusal;

fn ours(toolbox: &str, guest_agent: &str) -> Environment {
    Environment {
        engine: SandboxEngine::Firecracker,
        root: Root::Toolbox {
            digest: toolbox.into(),
        },
        guest_agent: Some(guest_agent.into()),
    }
}

/// A ref restores on another build of the toolbox and the guest agent, since
/// it holds files, and never on the host's own root, refused naming
/// `environment`; the ref states what it was built with.
#[test]
fn test_a_ref_restores_across_builds_and_never_across_roots() {
    let id = fresh_sandbox_id();
    let taken = ours("sha256-toolbox", "sha256-agent");
    let snapshot = SnapshotRef::new(id.clone(), taken.clone(), 7, SnapshotFormat::Files);
    let host = Environment {
        engine: taken.engine,
        root: Root::Host,
        guest_agent: None,
    };

    snapshot.restores_on(&taken).unwrap();
    snapshot
        .restores_on(&ours("sha256-toolbox", "sha256-other"))
        .unwrap();
    snapshot
        .restores_on(&ours("sha256-other", "sha256-agent"))
        .unwrap();
    snapshot
        .restores_on(&ours("sha256-other", "sha256-other"))
        .unwrap();
    let crossed = snapshot.restores_on(&host).err();
    assert_eq!(
        crossed.and_then(|refused| refused.snapshot_refusal()),
        Some(SnapshotRefusal::Environment)
    );
    let from_host = SnapshotRef::new(id.clone(), host, 7, SnapshotFormat::Files);
    assert_eq!(
        from_host
            .restores_on(&taken)
            .err()
            .and_then(|refused| refused.snapshot_refusal()),
        Some(SnapshotRefusal::Environment)
    );
    assert_eq!(snapshot.id(), &id);
    assert_eq!(snapshot.environment(), &taken);
    assert_eq!(snapshot.generation(), 7);
    assert_eq!(snapshot.format(), SnapshotFormat::Files);
    assert_eq!(SnapshotRefusal::Generation.to_string(), "generation");
}
