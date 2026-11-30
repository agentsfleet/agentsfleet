//! What a sandbox failure says about itself, apart from its code.

use af_core::error_code::{Coded, ErrorCode};

use super::{EgressRefusal, EngineFailure, Error, egress_refused, refused};

/// Each egress refusal says the sentence an operator has always read for it,
/// byte for byte, whatever value a test or a log line tells it apart by.
#[test]
fn test_each_egress_refusal_keeps_its_sentence() {
    let chains = vec![
        "ip filter FORWARD".to_owned(),
        "inet ufw forward".to_owned(),
    ];
    let sentences = [
        (
            EgressRefusal::ForwardingOff,
            "the host does not forward IPv4 (net.ipv4.ip_forward is not 1)",
        ),
        (
            EgressRefusal::ForwardDropped(chains),
            "a forward chain on the host drops by policy, so no allowlisted connection would \
             pass: ip filter FORWARD, inet ufw forward",
        ),
        (
            EgressRefusal::NoSlot,
            "every egress slot on this host is held by a running sandbox",
        ),
        (
            EgressRefusal::HeldElsewhere,
            "another runner process owns this host's egress tables and links",
        ),
        (
            EgressRefusal::NoScope,
            "the sandbox was built to no allowlist, so it has no addresses to replace",
        ),
        (
            EgressRefusal::Stale {
                asked: 3,
                in_force: 4,
            },
            "egress plan 3 is older than plan 4, which is in force",
        ),
        (
            EgressRefusal::NotInForce { asked: 5 },
            "egress plan 5 never read back in force",
        ),
    ];

    for (refusal, sentence) in sentences {
        let label = refusal.as_str();
        let failure = egress_refused(refusal.clone());

        // pin test: literal is the contract
        assert_eq!(
            failure.detail(),
            format!("the run's egress was refused: {sentence}"),
            "{label}"
        );
        assert_eq!(failure.egress_refusal(), Some(&refusal));
    }
}

/// Each egress refusal is logged under a name of its own, the `refusal` field
/// a filter on `egress_scope_refused` or `egress_probe_failed` tells them
/// apart by.
#[test]
fn test_each_egress_refusal_is_logged_under_its_own_name() {
    let names = [
        (EgressRefusal::ForwardingOff, "forwarding_off"),
        (EgressRefusal::ForwardDropped(Vec::new()), "forward_dropped"),
        (EgressRefusal::NoSlot, "no_slot"),
        (EgressRefusal::HeldElsewhere, "held_elsewhere"),
        (EgressRefusal::NoScope, "no_scope"),
        (
            EgressRefusal::Stale {
                asked: 3,
                in_force: 4,
            },
            "stale_plan",
        ),
        (EgressRefusal::NotInForce { asked: 5 }, "plan_not_in_force"),
    ];

    for (refusal, name) in names {
        // pin test: literal is the contract
        assert_eq!(refusal.as_str(), name, "{refusal:?}");
    }
}

/// An engine's own failure, carrying a seam refusal or not, as a building
/// block's error does.
#[derive(Debug, thiserror::Error)]
#[error("the launcher went away")]
struct Launcher {
    carried: Option<Error>,
}

impl Coded for Launcher {
    fn code(&self) -> ErrorCode {
        af_core::error_code::INTERNAL_OPERATION_FAILED
    }

    fn told(&self) -> String {
        self.to_string()
    }
}

impl EngineFailure for Launcher {
    fn seam(&self) -> Option<&Error> {
        self.carried.as_ref()
    }
}

/// A seam refusal an engine's failure carries is still read as the seam's
/// across the seam, and a failure of the engine's own is told as itself.
#[test]
fn test_an_engine_failure_keeps_the_seam_refusal_it_carries() {
    let missing = Error::engine(Launcher {
        carried: Some(refused("erofs")),
    });
    let own = Error::engine(Launcher { carried: None });

    assert_eq!(missing.missing_mechanism(), Some("erofs"));
    assert_eq!(own.missing_mechanism(), None);
    assert_eq!(own.egress_refusal(), None);
    assert!(!own.is_ambiguous());
    assert_eq!(own.detail(), "the launcher went away");
    assert_eq!(own.told(), "the launcher went away");
    assert!(own.to_string().starts_with("[UZ-"), "{own}");
    // A debug print of the failure is the engine's own, whatever wraps it.
    assert!(
        format!("{own:?}").contains("Launcher { carried: None }"),
        "{own:?}"
    );
}

/// A chunk store's failure crosses the seam under its own code, and a
/// refused snapshot says what it names that the sandbox does not hold.
#[tokio::test]
async fn test_a_chunk_store_failure_keeps_its_code() {
    use af_chunk_store::ChunkStore as _;

    let forgotten = af_chunk_store::MemoryStore::default()
        .forget(&crate::engine::fresh_sandbox_id())
        .await
        .err()
        .map(Error::from);
    assert_eq!(
        forgotten.map(|error| error.code()),
        Some(af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    let refused = super::snapshot_refused(super::SnapshotRefusal::Environment);
    assert_eq!(
        refused.snapshot_refusal(),
        Some(super::SnapshotRefusal::Environment)
    );
    assert_eq!(
        refused.code(),
        af_core::error_code::INTERNAL_OPERATION_FAILED
    );
    assert!(
        refused.detail().contains("no such environment"),
        "{}",
        refused.detail()
    );
}
