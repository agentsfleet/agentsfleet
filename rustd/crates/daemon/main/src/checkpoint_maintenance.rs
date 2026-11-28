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
        tracing::info!(
            event = "checkpoint_maintenance_pass",
            owners = pass.owners,
            bases = pass.bases,
            objects = pass.objects,
            purged = pass.purged,
            deferred = pass.deferred
        );
    }
}
