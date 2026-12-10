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
