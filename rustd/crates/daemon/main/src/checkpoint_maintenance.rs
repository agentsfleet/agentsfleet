//! The checkpoint maintenance worker, spawned here and nowhere else.
//!
//! `afd_fleet` knows what a pass collects: expired and superseded generations,
//! every ancestor a remaining delta names kept, then the objects no committed
//! generation names, then their remote deletes. This file knows that this
//! daemon walks them on a timer, so the bucket is only ever deleted from by the
//! daemon that holds its credential.
//!
//! ```text
//!   tick ─► pass ─► pass … until a pass collects nothing and the walk wrapped
//!   cancel ─► the pass in flight is dropped; its transaction rolls back
//! ```

use afd_fleet::durable_task::{
    CHECKPOINT_MAINTENANCE_PERIOD, CheckpointMaintenance, CheckpointMaintenanceCursor,
    DurableTaskLifecycle as _, DurableTasks,
};
use tokio_util::sync::CancellationToken;

use crate::supervisor::Supervisor;

/// The supervised name of the checkpoint maintenance worker.
pub const CHECKPOINT_MAINTENANCE: &str = "checkpoint_maintenance";

/// Starts the checkpoint maintenance worker under `supervisor`.
///
/// Every [`CHECKPOINT_MAINTENANCE_PERIOD`] it walks every checkpoint owner
/// once, a bounded pass at a time, and goes on while a pass collected
/// something, so a backlog drains at the pace Postgres and the bucket answer.
pub(crate) fn spawn(supervisor: &mut Supervisor, tasks: DurableTasks) {
    supervisor.spawn(CHECKPOINT_MAINTENANCE, async move |token| {
        run(&tasks, &token).await;
    });
}

async fn run(tasks: &DurableTasks, token: &CancellationToken) {
    let mut cursor = CheckpointMaintenanceCursor::default();
    let mut ticks = tokio::time::interval(CHECKPOINT_MAINTENANCE_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = token.cancelled() => return,
            _tick = ticks.tick() => {}
        }
        loop {
            let pass = tokio::select! {
                () = token.cancelled() => return,
                pass = tasks.maintain_checkpoints(&mut cursor) => pass,
            };
            match pass {
                Ok(pass) if collected(&pass) || cursor.walking() => logged(&pass),
                Ok(pass) => {
                    logged(&pass);
                    break;
                }
                Err(failure) => {
                    let error_code = failure.code();
                    tracing::warn!(event = "checkpoint_maintenance_failed", %error_code);
                    break;
                }
            }
        }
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
