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
                    let error_code = failure.code();
                    tracing::warn!(event = "checkpoint_maintenance_failed", %error_code);
                    errored = true;
                    break;
                }
            }
        }
        let next_due = if errored {
            Some(tokio::time::Instant::now() + DB_ERROR_RETRY)
        } else if deferred_any {
            Some(tokio::time::Instant::now() + CONTENDED_RETRY)
        } else {
            match tasks.next_checkpoint_maintenance_delay().await {
                Ok(delay) => {
                    delay.map(|d| tokio::time::Instant::now() + d.max(ZERO_PROGRESS_FLOOR))
                }
                Err(failure) => {
                    let error_code = failure.code();
                    tracing::warn!(event = "checkpoint_maintenance_next_due_failed", %error_code);
                    Some(tokio::time::Instant::now() + DB_ERROR_RETRY)
                }
            }
        };
        tokio::select! {
            biased;
            () = token.cancelled() => return,
            () = pinged(&mut wake) => {}
            () = afd_bus::sleep_until_some(next_due) => {}
        }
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
}
