//! Registration of distinct chunks with bounded backoff while another live
//! writer finishes uploading a shared checkpoint object.
//!
//! Uses only the runner's existing backoff policy, the plan's daemon-issued
//! transfer deadline, and the run's cancellation token — no extra cap or
//! timeout is invented.

use std::collections::BTreeMap;

use af_core::clock;
use af_wire::durable_task::{CHECKPOINT_BATCH, CheckpointObjectStatus, CheckpointPlaintext};
use tokio_util::sync::CancellationToken;

use super::{
    Object,
    catalog::Catalog,
    uploads::{Publisher, Registered, millis},
};
use crate::{Result, config::RuntimePolicy, error};

/// Existing custody bounds for waiting out a `CheckpointObjectStatus::Busy`
/// response during object registration.
#[derive(Clone, Copy)]
pub(super) struct BusyBudget<'a> {
    pub(super) runtime: RuntimePolicy,
    pub(super) operation_deadline: jiff::Timestamp,
    pub(super) stop: &'a CancellationToken,
}

/// Per-save wait state shared across retries of busy registration batches.
#[derive(Default)]
struct BusyWait {
    pauses: Option<backon::ExponentialBackoff>,
    deadline: Option<tokio::time::Instant>,
    polls: u32,
}

impl BusyWait {
    /// Pauses until the next backoff slot or until `budget.operation_deadline`
    /// lapses. Returns `Ok(true)` to retry registration, `Ok(false)` once the
    /// transfer window has ended, or `Err` if the run was cancelled.
    async fn pause(&mut self, budget: Option<BusyBudget<'_>>) -> Result<bool> {
        let Some(budget) = budget else {
            return Ok(false);
        };
        let deadline = *self.deadline.get_or_insert_with(|| {
            let remaining = clock::elapsed(clock::now(), budget.operation_deadline);
            tokio::time::Instant::now() + remaining
        });
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() || budget.operation_deadline <= clock::now() {
            return Ok(false);
        }
        let pauses = self.pauses.get_or_insert_with(|| budget.runtime.endless());
        let Some(pause) = pauses.next() else {
            return Ok(false);
        };
        self.polls = self.polls.saturating_add(1);
        let wait = pause.min(remaining);
        let wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        tracing::debug!(
            event = "checkpoint_object_busy_poll",
            polls = self.polls,
            wait_ms
        );
        let slept = budget
            .stop
            .run_until_cancelled(tokio::time::sleep(wait))
            .await;
        if slept.is_none() {
            return Err(error::config("checkpoint capture was cancelled"));
        }
        Ok(tokio::time::Instant::now() < deadline && clock::now() < budget.operation_deadline)
    }
}

/// Registers every distinct chunk of `catalog`, in strictly ascending key
/// order across bounded batches: each chunk's object, and the objects the
/// daemon holds no bytes for yet.
///
/// When a batch encounters a `Busy` object being uploaded by another live
/// writer, registration waits out only the busy descriptors of that batch
/// before moving to the next batch. Paired with the daemon skipping new object
/// inserts on a busy batch, ascending key order prevents AB/BA deadlocks
/// across concurrent saves.
///
/// # Errors
/// A registration failed, the save was cancelled, or a chunk remained busy
/// past the transfer window.
pub(super) async fn register(
    publisher: &mut impl Publisher,
    catalog: &Catalog,
) -> Result<Registered> {
    let chunks: Vec<_> = catalog.chunks.iter().collect();
    let mut ids = BTreeMap::new();
    let mut missing: BTreeMap<String, Object> = BTreeMap::new();
    let mut busy_wait = BusyWait::default();
    let started = tokio::time::Instant::now();
    for batch in chunks.chunks(CHECKPOINT_BATCH) {
        let mut pending: Vec<(&String, CheckpointPlaintext)> = batch
            .iter()
            .map(|(key, chunk)| (*key, chunk.descriptor.clone()))
            .collect();
        loop {
            let descriptors = pending
                .iter()
                .map(|(_, descriptor)| descriptor.clone())
                .collect();
            let objects = publisher.register(descriptors).await?;
            publisher.registered(&objects, chunks.len()).await;
            let mut busy = Vec::new();
            for ((key, descriptor), object) in pending.into_iter().zip(objects) {
                match object.status {
                    CheckpointObjectStatus::Busy => busy.push((key, descriptor)),
                    CheckpointObjectStatus::Reused => {
                        ids.insert(key.clone(), object.object_id.clone());
                    }
                    CheckpointObjectStatus::Missing => {
                        ids.insert(key.clone(), object.object_id.clone());
                        missing.insert(key.clone(), object);
                    }
                }
            }
            if busy.is_empty() {
                break;
            }
            if !busy_wait.pause(publisher.busy_budget()).await? {
                return Err(error::capture_unavailable(
                    "checkpoint chunk has another live writer",
                ));
            }
            pending = busy;
        }
    }
    if busy_wait.polls > 0 {
        tracing::info!(
            event = "checkpoint_object_busy_wait",
            polls = busy_wait.polls,
            waited_ms = millis(started.elapsed()),
            outcome = "resolved"
        );
    }
    Ok((ids, missing))
}
