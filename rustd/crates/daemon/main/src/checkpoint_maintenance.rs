//! The checkpoint maintenance worker, spawned here and nowhere else.
//!
//! `afd_fleet` knows what a pass collects: expired and superseded generations,
//! every ancestor a remaining delta names kept, then the objects no committed
//! generation names, then their remote deletes. This worker mirrors
//! `afd_outbound::worker`: zero timed polling when idle — sleeps indefinitely
//! until a `af.checkpoint.maintenance.wake` (or bus gap) or the single earliest
//! retention/orphan/purge deadline read from Postgres.
//!
//! ```text
//!   boot / wake / gap / deadline ─► pass … until idle ─► sleep_until_some(next_due)
//!   cancel ─► the pass in flight is dropped; its transaction rolls back
//! ```

use std::time::Duration;

use afd_bus::Subscription;
use afd_fleet::durable_task::{
    CheckpointMaintenance, CheckpointMaintenanceCursor, DurableTaskLifecycle as _, DurableTasks,
};
use tokio_util::sync::CancellationToken;

use crate::supervisor::Supervisor;

/// The supervised name of the checkpoint maintenance worker.
pub const CHECKPOINT_MAINTENANCE: &str = "checkpoint_maintenance";

/// Retry delay used ONLY after a Postgres error, never when idle.
const DB_ERROR_RETRY: Duration = Duration::from_secs(5);
/// Backoff when a maintenance pass defers work due to row-lock contention.
const CONTENDED_RETRY: Duration = Duration::from_secs(1);
/// Minimum sleep floor when a zero-progress pass still sees a due deadline.
const ZERO_PROGRESS_FLOOR: Duration = Duration::from_millis(250);

/// Starts the zero-idle-poll checkpoint maintenance worker under `supervisor`,
/// subscribed to [`afd_bus::Subject::CheckpointMaintenanceWake`].
///
/// # Errors
/// Fails boot if the NATS wake subscription cannot open.
pub(crate) async fn spawn(
    supervisor: &mut Supervisor,
    bus: &afd_bus::Handle,
    tasks: DurableTasks,
) -> afd_bus::Result<()> {
    let wake = bus
        .subscribe(&afd_bus::Subject::CheckpointMaintenanceWake)
        .await?;
    supervisor.spawn(CHECKPOINT_MAINTENANCE, async move |token| {
        run(&tasks, Some(wake), &token).await;
    });
    Ok(())
}

async fn run(tasks: &DurableTasks, mut wake: Option<Subscription>, token: &CancellationToken) {
    let mut cursor = CheckpointMaintenanceCursor::default();
    while !token.is_cancelled() {
        let mut errored = false;
        let mut deferred_any = false;
        loop {
            let pass = tokio::select! {
                biased;
                () = token.cancelled() => return,
                pass = tasks.maintain_checkpoints(&mut cursor) => pass,
            };
            match pass {
                Ok(pass) if collected(&pass) || cursor.walking() => {
                    deferred_any |= pass.deferred > 0;
                    logged(&pass);
                }
                Ok(pass) => {
                    deferred_any |= pass.deferred > 0;
                    logged(&pass);
                    break;
                }
                Err(failure) => {
                    warn_db_error("checkpoint_maintenance_failed", &failure);
                    errored = true;
                    break;
                }
            }
        }
        let next_due = next_sleep_deadline(
            errored,
            deferred_any,
            if errored || deferred_any {
                None
            } else {
                match tasks.next_checkpoint_maintenance_delay().await {
                    Ok(delay) => delay,
                    Err(failure) => {
                        warn_db_error("checkpoint_maintenance_next_due_failed", &failure);
                        Some(DB_ERROR_RETRY)
                    }
                }
            },
        );
        tokio::select! {
            biased;
            () = token.cancelled() => return,
            () = pinged(&mut wake) => {}
            () = afd_bus::sleep_until_some(next_due) => {}
        }
    }
}

/// Logs a datastore error during checkpoint maintenance without panicking.
fn warn_db_error(event: &'static str, failure: &afd_fleet::Error) {
    let error_code = failure.code().as_str();
    tracing::warn!(event, error_code);
}

/// Computes the next wake deadline from pass error/deferral flags and Postgres delay.
fn next_sleep_deadline(
    errored: bool,
    deferred_any: bool,
    delay: Option<Duration>,
) -> Option<tokio::time::Instant> {
    let now = tokio::time::Instant::now();
    if errored {
        Some(now + DB_ERROR_RETRY)
    } else if deferred_any {
        Some(now + CONTENDED_RETRY)
    } else {
        delay.map(|d| now + d.max(ZERO_PROGRESS_FLOOR))
    }
}

/// Returns on the next wake or gap, or stays pending once the subscription closes.
async fn pinged(wake: &mut Option<Subscription>) {
    let Some(subscription) = wake.as_mut() else {
        return std::future::pending().await;
    };
    if let Err(failure) = subscription.recv().await {
        let error_code = failure.code().as_str();
        let reason = failure.reason();
        tracing::warn!(
            error_code,
            reason,
            event = "checkpoint_maintenance_wake_closed"
        );
        *wake = None;
    }
}

/// Whether a pass removed anything, so the next may find more behind its batch.
const fn collected(pass: &CheckpointMaintenance) -> bool {
    pass.owners > 0 || pass.bases > 0 || pass.objects > 0 || pass.purged > 0
}

fn logged(pass: &CheckpointMaintenance) {
    if collected(pass) || pass.deferred > 0 {
        let event = "checkpoint_maintenance_pass";
        let CheckpointMaintenance {
            owners,
            bases,
            objects,
            purged,
            deferred,
        } = *pass;
        tracing::info!(event, owners, bases, objects, purged, deferred);
    }
}

#[cfg(test)]
mod tests {
    use af_core::test_util::trace::Capture;
    use afd_fleet::durable_task::CheckpointMaintenance;

    use super::{collected, logged};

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
    #[expect(
        clippy::expect_used,
        reason = "test assertion: non-idle sleep deadlines must return Some"
    )]
    fn next_sleep_deadline_selects_backoff_or_exact_delay() {
        use std::time::Duration;

        use super::{CONTENDED_RETRY, DB_ERROR_RETRY, ZERO_PROGRESS_FLOOR, next_sleep_deadline};

        let err_at = next_sleep_deadline(true, false, None).expect("error schedules retry");
        assert!(err_at > tokio::time::Instant::now() + DB_ERROR_RETRY - Duration::from_secs(1));

        let def_at = next_sleep_deadline(false, true, None).expect("deferral backs off");
        assert!(
            def_at > tokio::time::Instant::now() + CONTENDED_RETRY - Duration::from_millis(200)
        );

        let floor_at =
            next_sleep_deadline(false, false, Some(Duration::ZERO)).expect("zero delay gets floor");
        assert!(
            floor_at
                > tokio::time::Instant::now() + ZERO_PROGRESS_FLOOR - Duration::from_millis(50)
        );
        assert!(next_sleep_deadline(false, false, None).is_none());
    }

    #[tokio::test]
    async fn run_logs_and_backs_off_when_database_is_unreachable() {
        use std::sync::Arc;
        use std::time::Duration;

        use af_crypto::{entropy::Entropy, secret::Kek};
        use afd_fleet::durable_task::{DurableTaskDependencies, DurableTasks};
        use afd_fleet::run::Runs;
        use afd_turns::Turns;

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
        let token = tokio_util::sync::CancellationToken::new();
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
}
