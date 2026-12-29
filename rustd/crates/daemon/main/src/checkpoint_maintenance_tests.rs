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
use afd_db::test_util::statements::{Window, counted_database};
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

fn tasks_on(db: afd_db::Db, bus: afd_bus::Handle) -> DurableTasks {
    let runs = Runs::new(db.clone(), bus.clone(), Entropy::new());
    let turns = Turns::new(db.clone(), bus, Entropy::new());
    DurableTasks::new(
        runs,
        turns,
        DurableTaskDependencies {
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
    )
}

fn unreachable_tasks() -> DurableTasks {
    tasks_on(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
    )
}

fn failed_count(capture: &Capture) -> usize {
    capture
        .events()
        .iter()
        .filter(|event| event.field("event") == Some("checkpoint_maintenance_failed"))
        .count()
}

async fn wait_for_failures(capture: &Capture, target: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        if failed_count(capture) >= target {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn run_logs_and_backs_off_when_database_is_unreachable() {
    let capture = Capture::install();
    let tasks = unreachable_tasks();
    let token = CancellationToken::new();
    let cancel = token.clone();
    let watcher = async {
        wait_for_failures(&capture, 1).await;
        cancel.cancel();
    };
    tokio::join!(super::run(&tasks, None, &token), watcher);
    assert!(
        failed_count(&capture) >= 1,
        "database failure must log checkpoint_maintenance_failed"
    );
}

async fn detached_wake() -> (
    afd_bus::Handle,
    afd_bus::test_util::Server,
    afd_bus::Subscription,
) {
    let (bus, server) = afd_bus::test_util::detached().expect("detached bus");
    let sub = bus
        .subscribe(&Subject::CheckpointMaintenanceWake)
        .await
        .expect("subscribe");
    (bus, server, sub)
}

#[tokio::test]
async fn closed_wake_subscription_is_logged_and_dropped() {
    let capture = Capture::install();
    let (bus, _server, sub) = detached_wake().await;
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

#[tokio::test]
async fn pinged_coalesces_queued_wakes_and_receives_subsequent_wake() {
    let capture = Capture::install();
    let (bus, server, sub) = detached_wake().await;
    for _ in 0..10 {
        server.publish(&Subject::CheckpointMaintenanceWake, "");
    }
    let mut wake = Some(sub);
    tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake))
        .await
        .expect("first wake resolves promptly");
    assert!(
        tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake))
            .await
            .is_err(),
        "all 10 queued wakes must drain into one wakeup"
    );
    server.publish(&Subject::CheckpointMaintenanceWake, "");
    tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake))
        .await
        .expect("subsequent wake after drain still resolves");
    for _ in 0..3 {
        server.publish(&Subject::CheckpointMaintenanceWake, "");
    }
    bus.shutdown().await.expect("shutdown bus");
    tokio::time::timeout(Duration::from_millis(50), pinged(&mut wake))
        .await
        .expect("queued wakes followed by close resolve once");
    assert!(wake.is_none(), "closure while draining drops wake");
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("event") == Some("checkpoint_maintenance_wake_closed"))
    );
}

#[tokio::test]
async fn run_coalesces_burst_of_queued_wakes_into_one_pass_and_honors_follow_up_wake() {
    let capture = Capture::install();
    let tasks = unreachable_tasks();
    let (_bus, server, sub) = detached_wake().await;
    let token = CancellationToken::new();
    let cancel = token.clone();
    let driver = async {
        wait_for_failures(&capture, 1).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        for _ in 0..10 {
            server.publish(&Subject::CheckpointMaintenanceWake, "");
        }
        wait_for_failures(&capture, 2).await;
        // `unreachable_db` times out after ~100ms per pass; 350ms proves no extra burst passes fire.
        tokio::time::sleep(Duration::from_millis(350)).await;
        let burst = failed_count(&capture) - 1;
        assert_eq!(burst, 1, "10 queued wakes must coalesce into 1 sweep");
        server.publish(&Subject::CheckpointMaintenanceWake, "");
        wait_for_failures(&capture, 3).await;
        assert_eq!(failed_count(&capture), 3, "follow-up wake runs one pass");
        cancel.cancel();
    };
    tokio::join!(super::run(&tasks, Some(sub), &token), driver);
}

async fn wait_for_next_due(window: &Window, target: u64) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if window
            .snapshot()
            .await
            .calls_containing("runner.checkpoint_purges")
            >= target
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn pass_counts(ran: &afd_db::test_util::statements::Ran) -> (u64, u64) {
    (
        ran.calls_containing("WITH page AS MATERIALIZED"),
        ran.calls_containing("runner.checkpoint_purges"),
    )
}

async fn assert_burst_coalesced(
    owner: &afd_db::Db,
    boot: Window,
    server: &afd_bus::test_util::Server,
    cancel: CancellationToken,
) {
    wait_for_next_due(&boot, 1).await;
    drop(boot);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let burst = Window::open(owner).await;
    for _ in 0..10 {
        server.publish(&Subject::CheckpointMaintenanceWake, "");
    }
    wait_for_next_due(&burst, 1).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let ran = burst.snapshot().await;
    assert_eq!(
        pass_counts(&ran),
        (1, 1),
        "10 queued wakes must coalesce into 1 sweep + 1 next_due: {:?}",
        ran.statements()
    );
    server.publish(&Subject::CheckpointMaintenanceWake, "");
    wait_for_next_due(&burst, 2).await;
    let final_ran = burst.close().await;
    cancel.cancel();
    assert_eq!(
        pass_counts(&final_ran),
        (2, 2),
        "follow-up wake runs 1 pass"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_checkpoint_maintenance_coalesces_burst_wakes() {
    let (lane, owner) = counted_database().await;
    let db = lane.open(afd_db::config::DbRole::Api, &[]).await;
    let (bus, server, sub) = detached_wake().await;
    let tasks = tasks_on(db.clone(), bus);
    let boot = Window::open(&owner).await;
    let token = CancellationToken::new();
    tokio::join!(
        super::run(&tasks, Some(sub), &token),
        assert_burst_coalesced(&owner, boot, &server, token.clone()),
    );
    db.close().await;
    owner.close().await;
    lane.cleanup().await;
}
