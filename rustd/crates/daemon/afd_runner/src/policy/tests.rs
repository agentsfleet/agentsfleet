//! The whole decode matrix, with no datastore anywhere near it.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use super::*;
use af_wire::runner::{NetworkPolicy, SandboxTier};

/// Columns that spell a whole assignment decode to it.
#[test]
fn test_decode_resolves_a_fully_assigned_row() {
    let columns = AssignmentColumns {
        durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
        decision_model_id: None,
        sandbox_tier: "firecracker".to_owned(),
        network_policy: "allow_all".to_owned(),
        registry_allowlist_json: r#"["registry.npmjs.org","pypi.org"]"#.to_owned(),
        worker_count: 4,
    };

    let decoded = columns
        .decode()
        .expect("every column is present and readable");

    assert_eq!(decoded.sandbox_tier, SandboxTier::Firecracker);
    assert_eq!(decoded.network_policy, NetworkPolicy::AllowAll);
    assert_eq!(
        decoded.registry_allowlist,
        ["registry.npmjs.org", "pypi.org"]
    );
    assert_eq!(decoded.worker_count, 4);
}

/// An unreadable policy column fails the read, naming the column, rather
/// than completing the assignment with a guess.
#[test]
fn test_decode_refuses_every_unreadable_column() {
    let sound = AssignmentColumns {
        durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
        decision_model_id: None,
        sandbox_tier: "firecracker".to_owned(),
        network_policy: "allow_all".to_owned(),
        registry_allowlist_json: "[]".to_owned(),
        worker_count: 1,
    };
    assert!(sound.decode().is_ok(), "the control row must decode");

    let broken = [
        (
            AssignmentColumns {
                network_policy: "open_sesame".to_owned(),
                ..sound.clone()
            },
            COLUMN_NETWORK_POLICY,
        ),
        (
            AssignmentColumns {
                decision_model_id: None,
                sandbox_tier: "quantum_cage".to_owned(),
                ..sound.clone()
            },
            COLUMN_SANDBOX_TIER,
        ),
        (
            AssignmentColumns {
                registry_allowlist_json: "not-json".to_owned(),
                ..sound
            },
            COLUMN_REGISTRY_ALLOWLIST,
        ),
    ];
    for (columns, column) in broken {
        let refused = columns
            .decode()
            .expect_err("an unreadable column must fail the read");
        assert_eq!(refused.code(), af_core::error_code::INTERNAL_DB_QUERY);
        assert!(
            refused.to_string().contains(column),
            "the refusal names `{column}`: {refused}"
        );
    }
}

/// A stored count outside the shared bounds is clamped on the way out.
#[test]
fn test_decode_clamps_a_row_edited_out_of_band() {
    let out_of_range = |workers: i32| AssignmentColumns {
        durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
        decision_model_id: None,
        sandbox_tier: "firecracker".to_owned(),
        network_policy: "allow_all".to_owned(),
        registry_allowlist_json: "[]".to_owned(),
        worker_count: workers,
    };

    let below = out_of_range(-7);
    let above = out_of_range(i32::MAX);
    let floor = below.decode().expect("a clamped row still decodes");
    let ceiling = above.decode().expect("a clamped row still decodes");

    assert_eq!(floor.worker_count, af_core::limits::MIN_WORKERS);
    assert_eq!(ceiling.worker_count, af_core::limits::MAX_WORKERS);
}

/// A steady verdict is recognised as steady; a moved one as moved.
#[test]
fn test_stored_verdict_detects_only_real_movement() {
    let healthy = StoredVerdict { reason: None };
    let degraded = StoredVerdict {
        reason: Some(crate::reconcile::REASON_NO_CAPABILITY_REPORT.to_owned()),
    };
    let fresh = Verdict::Degraded {
        reason: crate::reconcile::REASON_NO_CAPABILITY_REPORT,
    };

    assert!(healthy.differs_from(fresh), "healthy row, degraded verdict");
    assert!(
        !degraded.differs_from(fresh),
        "the same degradation is not movement"
    );
    assert!(
        degraded.differs_from(Verdict::Healthy),
        "cleared is movement"
    );
    assert!(
        !healthy.differs_from(Verdict::Healthy),
        "steady health writes nothing"
    );
}

/// Only a degraded row meeting a healthy verdict is a recovery: a host that
/// was healthy all along, or is still degraded, cleared nothing.
#[test]
fn only_a_healthy_verdict_over_a_degraded_row_clears_it() {
    let healthy = StoredVerdict { reason: None };
    let degraded = StoredVerdict {
        reason: Some(crate::reconcile::REASON_NO_CAPABILITY_REPORT.to_owned()),
    };
    let still = Verdict::Degraded {
        reason: crate::reconcile::REASON_NO_CAPABILITY_REPORT,
    };

    assert!(degraded.cleared_by(Verdict::Healthy));
    assert!(!degraded.cleared_by(still), "still degraded");
    assert!(!healthy.cleared_by(Verdict::Healthy), "never degraded");
    assert!(!healthy.cleared_by(still), "a fresh degradation");
}
