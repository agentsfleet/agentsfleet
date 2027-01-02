//! Unit tests for `merge_check` check-run update rules.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet assertions fail loudly"
)]

use af_wire::durable_task::DurableTaskCheck as StoredCheck;

use super::wake::merge_check;
use crate::durable_task::DeliveredCheck;

#[test]
fn merge_check_updates_id_and_app_on_name_match() {
    let mut checks = vec![StoredCheck {
        id: 0,
        name: "lint".to_owned(),
        app: String::new(),
        status: "in_progress".to_owned(),
        conclusion: None,
    }];
    // Updating with zero id and empty app preserves existing fields and waits while in_progress.
    let woke_partial = merge_check(
        &mut checks,
        DeliveredCheck {
            id: 0,
            name: "lint",
            app: "",
            status: "in_progress",
            conclusion: None,
        },
    );
    assert!(!woke_partial);

    let woke = merge_check(
        &mut checks,
        DeliveredCheck {
            id: 42,
            name: "lint",
            app: "github-actions",
            status: "completed",
            conclusion: Some("success"),
        },
    );
    assert!(woke);
    assert_eq!(checks.len(), 1);
    let first = checks.first().expect("merged check");
    assert_eq!(first.id, 42);
    assert_eq!(first.app, "github-actions");
    assert_eq!(first.conclusion.as_deref(), Some("success"));

    unseen_failure(checks);
    distinguish_same_name();
}

fn unseen_failure(mut checks: Vec<StoredCheck>) {
    // Unseen check name pushes a new entry; failure wakes immediately even if others pending.
    let woke_new = merge_check(
        &mut checks,
        DeliveredCheck {
            id: 99,
            name: "test",
            app: "ci",
            status: "completed",
            conclusion: Some("failure"),
        },
    );
    assert!(woke_new);
    assert_eq!(checks.len(), 2);
}

fn distinguish_same_name() {
    let pending = StoredCheck {
        id: 41,
        name: "lint".to_owned(),
        app: String::new(),
        status: "in_progress".to_owned(),
        conclusion: None,
    };
    let delivered = DeliveredCheck {
        id: 42,
        name: "lint",
        app: "github-actions",
        status: "completed",
        conclusion: Some("success"),
    };
    for (id, app) in [(41, ""), (42, ""), (41, "github-actions")] {
        let other = StoredCheck {
            id,
            app: app.to_owned(),
            ..pending.clone()
        };
        let mut checks = vec![other.clone()];
        assert!(!merge_check(&mut checks, delivered));
        assert!(!merge_check(&mut checks, delivered));
        assert_eq!(checks.first(), Some(&other));
        assert_eq!(checks.len(), 2);
    }

    let mut legacy = vec![pending.clone()];
    for id in [0, 41] {
        let anonymous = DeliveredCheck {
            id,
            app: "",
            ..delivered
        };
        assert!(!merge_check(&mut legacy, anonymous));
        assert_eq!(legacy.first(), Some(&pending));
    }
    let missing = StoredCheck { id: 0, ..pending };
    let mut ambiguous = vec![missing.clone(), missing.clone()];
    assert!(!merge_check(&mut ambiguous, delivered));
    assert_eq!(ambiguous.first(), Some(&missing));
    assert_eq!(ambiguous.len(), 3);
}

#[test]
fn wait_recheck_delay_backs_off_sparsely_to_thirty_minutes() {
    use std::time::Duration;
    assert_eq!(super::wait_recheck_delay(0), Duration::from_mins(5));
    assert_eq!(super::wait_recheck_delay(1), Duration::from_mins(5));
    assert_eq!(super::wait_recheck_delay(2), Duration::from_mins(15));
    assert_eq!(super::wait_recheck_delay(3), Duration::from_mins(30));
    assert_eq!(super::wait_recheck_delay(99), Duration::from_mins(30));
}
