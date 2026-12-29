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

use std::future::Future as _;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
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
        drain_ready(&mut wake);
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
        let delay = if errored || deferred_any {
            None
        } else {
            tasks
                .next_checkpoint_maintenance_delay()
                .await
                .unwrap_or_else(|failure| {
                    warn_db_error("checkpoint_maintenance_next_due_failed", &failure);
                    Some(DB_ERROR_RETRY)
                })
        };
        let next_due = next_sleep_deadline(errored, deferred_any, delay);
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

/// Returns on the next wake or gap after coalescing any already-buffered wakes,
/// or stays pending once the subscription closes.
async fn pinged(wake: &mut Option<Subscription>) {
    let Some(subscription) = wake.as_mut() else {
        return std::future::pending().await;
    };
    match subscription.recv().await {
        Ok(_) => drain_ready(wake),
        Err(failure) => close_wake(wake, &failure),
    }
}

/// Drains wake messages already buffered on `wake` without blocking so a burst
/// triggers one maintenance pass; logs and drops `wake` if closure is observed.
fn drain_ready(wake: &mut Option<Subscription>) {
    let Some(subscription) = wake.as_mut() else {
        return;
    };
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        let next = pin!(subscription.recv()).poll(&mut cx);
        match next {
            Poll::Ready(Ok(_)) => {}
            Poll::Ready(Err(failure)) => {
                close_wake(wake, &failure);
                return;
            }
            Poll::Pending => return,
        }
    }
}

/// Logs wake-subscription closure and clears the subscription handle.
fn close_wake(wake: &mut Option<Subscription>, failure: &afd_bus::Error) {
    let error_code = failure.code().as_str();
    let reason = failure.reason();
    let event = "checkpoint_maintenance_wake_closed";
    tracing::warn!(error_code, reason, event);
    *wake = None;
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
#[path = "checkpoint_maintenance_tests.rs"]
mod tests;
