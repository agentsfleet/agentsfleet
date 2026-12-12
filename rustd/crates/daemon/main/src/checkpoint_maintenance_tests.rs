//! Unit tests for `checkpoint_maintenance` logging, backoff deadlines, and closed wakes.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::test_util::trace::Capture;
use af_crypto::{entropy::Entropy, secret::Kek};
use afd_bus::Subject;
use afd_fleet::durable_task::{CheckpointMaintenance, DurableTaskDependencies, DurableTasks};
use afd_fleet::run::Runs;
use afd_turns::Turns;
use tokio_util::sync::CancellationToken;

use super::{
    CONTENDED_RETRY, DB_ERROR_RETRY, ZERO_PROGRESS_FLOOR, collected, logged, next_sleep_deadline,
    pinged,
};

const EVENT: &str = "checkpoint_maintenance_pass";

#[test]
fn a_pass_collected_something_when_any_count_but_the_deferred_one_is_above_zero() {
    assert!(!collected(&CheckpointMaintenance::default()));
    assert!(!collected(&CheckpointMaintenance {
        deferred: 9,
        ..CheckpointMaintenance::default()
    }));
    for pass in [
        CheckpointMaintenance {
            owners: 1,
            ..CheckpointMaintenance::default()
        },
        CheckpointMaintenance {
            bases: 1,
            ..CheckpointMaintenance::default()
        },
        CheckpointMaintenance {
            objects: 1,
            ..CheckpointMaintenance::default()
        },
        CheckpointMaintenance {
            purged: 1,
            ..CheckpointMaintenance::default()
        },
    ] {
        assert!(collected(&pass), "{pass:?}");
    }
}

#[test]
fn a_pass_that_removed_or_deferred_something_logs_each_count_and_an_idle_pass_logs_nothing() {
    let capture = Capture::install();

    logged(&CheckpointMaintenance::default());
    assert!(capture.events().is_empty(), "an idle pass says nothing");

    logged(&CheckpointMaintenance {
        owners: 1,
        bases: 2,
        objects: 3,
        purged: 4,
        deferred: 5,
    });
    logged(&CheckpointMaintenance {
        deferred: 7,
        ..CheckpointMaintenance::default()
    });

    let events = capture.events();
    assert_eq!(events.len(), 2);
    let counts: Vec<[Option<&str>; 6]> = events
        .iter()
        .map(|event| {
            ["event", "owners", "bases", "objects", "purged", "deferred"]
                .map(|field| event.field(field))
        })
        .collect();
    assert_eq!(
        counts,
        [
            [
                Some(EVENT),
                Some("1"),
                Some("2"),
                Some("3"),
                Some("4"),
                Some("5")
            ],
            [
                Some(EVENT),
                Some("0"),
                Some("0"),
                Some("0"),
                Some("0"),
                Some("7")
            ],
        ]
    );
}

#[test]
fn next_sleep_deadline_selects_backoff_or_exact_delay() {
    let err_at = next_sleep_deadline(true, false, None).expect("error schedules retry");
    assert!(err_at > tokio::time::Instant::now() + DB_ERROR_RETRY - Duration::from_secs(1));

    let def_at = next_sleep_deadline(false, true, None).expect("deferral backs off");
    assert!(def_at > tokio::time::Instant::now() + CONTENDED_RETRY - Duration::from_millis(200));

    let floor_at =
        next_sleep_deadline(false, false, Some(Duration::ZERO)).expect("zero delay gets floor");
    assert!(
        floor_at > tokio::time::Instant::now() + ZERO_PROGRESS_FLOOR - Duration::from_millis(50)
    );
    assert!(next_sleep_deadline(false, false, None).is_none());
}

#[tokio::test]
async fn run_logs_and_backs_off_when_database_is_unreachable() {
    let capture = Capture::install();
    let db = afd_db::test_util::unreachable_db();
    let bus = afd_bus::test_util::unreachable();
    let runs = Runs::new(db.clone(), bus.clone(), Entropy::new());
    let turns = Turns::new(db.clone(), bus, Entropy::new());
    let tasks = DurableTasks::new(
        runs,
        turns,
        DurableTaskDependencies {
            policy: afd_fleet::durable_task::policy::DurableTaskPolicy::default(),
            admin_workspace: None,
            biller: Arc::new(afd_billing::ledger::LedgerBiller::new(db.clone())),
            providers: afd_credential::provider::Providers::new(
                db,
                Arc::new(Kek::from_bytes([0x22; 32])),
                Entropy::new(),
            ),
            github: None,
            storage: None,
        },
    );
    let token = CancellationToken::new();
    let cancel = token.clone();
    let watcher = async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if capture
                .events()
                .iter()
                .any(|event| event.field("event") == Some("checkpoint_maintenance_failed"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cancel.cancel();
    };
    tokio::join!(super::run(&tasks, None, &token), watcher);
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("event") == Some("checkpoint_maintenance_failed")),
        "database failure must log checkpoint_maintenance_failed"
    );
}

#[tokio::test]
async fn closed_wake_subscription_is_logged_and_dropped() {
    let capture = Capture::install();
    let (bus, _server) = afd_bus::test_util::detached().expect("detached bus");
    let sub = bus
        .subscribe(&Subject::CheckpointMaintenanceWake)
        .await
        .expect("subscribe");
    bus.shutdown().await.expect("shutdown bus");
    let mut wake = Some(sub);

    let closed = tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake)).await;
    assert!(closed.is_ok(), "closed subscription wakes loop once");
    assert!(wake.is_none(), "closed subscription is dropped");
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("event") == Some("checkpoint_maintenance_wake_closed"))
    );
    let idle = tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake)).await;
    assert!(idle.is_err(), "dropped wake stays pending");
}
