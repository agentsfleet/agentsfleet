//! Run registrations preserve cancellation across worker scheduling and reconnects.
//!
//! A cancellation the daemon decided — a person's Stop, read from the run's
//! durable mark — is remembered beside the token it trips, so the run reports
//! `stopped` rather than a failure. Every other cancellation (a refused
//! session, a halt) trips the token alone.
//!
//! Credits never pass the engine's admission bound: a host whose memory or
//! disk admits fewer sandboxes than it has workers offers only as many
//! credits as it admits.

use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU64,
    sync::Arc,
};

use af_core::id::Uuid7;
use af_wire::protocol::Up;
use afr_engine::AdmissionBound;
use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::{Result, error::ErrorKind};

/// The event a capacity the admission bound holds below the worker count is
/// logged under.
const EVENT_CAPACITY_BOUNDED: &str = "runner_capacity_bounded";

#[derive(Debug, Default)]
pub(crate) struct Running {
    state: Mutex<State>,
    pub(crate) changed: Notify,
    inbox_notify: Notify,
    /// Wakes every capture waiting for a repository base when the daemon says
    /// one was saved (`Down::BaseReady`).
    pub(crate) bases_ready: Notify,
}

/// Capacity and registrations share one snapshot.
#[derive(Debug)]
struct State {
    runs: HashMap<Uuid7, CancellationToken>,
    /// Registered work still in the old stream's worker queue.
    queued: HashSet<Uuid7>,
    /// Lane (`fleet_id` or task lane) owned by each registered run.
    lanes: HashMap<Uuid7, Uuid7>,
    /// The registered runs the daemon stopped; each leaves with its registration.
    stopped: HashSet<Uuid7>,
    /// Registered runs whose inbox received an `InboxReady` wakeup since their last check.
    fold_waits: HashSet<Uuid7>,
    /// `InboxReady` wakeups (keyed by lane or run id) that arrived ahead of `Down::Run`,
    /// dropped with their session.
    early_fold_waits: HashSet<Uuid7>,
    capacity: usize,
    assignments_seen: u64,
    next_ready: NonZeroU64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            runs: HashMap::new(),
            queued: HashSet::new(),
            lanes: HashMap::new(),
            stopped: HashSet::new(),
            fold_waits: HashSet::new(),
            early_fold_waits: HashSet::new(),
            capacity: 0,
            assignments_seen: 0,
            next_ready: NonZeroU64::MIN,
        }
    }
}

impl Running {
    /// Offers `workers` credits, or as many as `bound` admits sandboxes when
    /// that is fewer. A bound below the worker count is logged each time it
    /// changes what is offered.
    pub(crate) fn capacity(&self, workers: usize, bound: Option<AdmissionBound>) {
        let admitted = bound.map_or(usize::MAX, |bound| {
            usize::try_from(bound.sandboxes_max).unwrap_or(usize::MAX)
        });
        let capacity = workers.min(admitted);
        let mut state = self.state.lock();
        if state.capacity != capacity {
            state.capacity = capacity;
            drop(state);
            if let Some(bound) = bound.filter(|_| admitted < workers) {
                bounded(workers, bound);
            }
            self.changed.notify_one();
        }
    }

    pub(crate) fn new_session(&self) {
        let mut state = self.state.lock();
        state.assignments_seen = 0;
        state.next_ready = NonZeroU64::MIN;
        state.early_fold_waits.clear();
        let active: Vec<Uuid7> = state.runs.keys().cloned().collect();
        let woke = !active.is_empty();
        state.fold_waits.extend(active);
        drop(state);
        if woke {
            self.inbox_notify.notify_waiters();
        }
    }

    pub(crate) fn ready(&self) -> Result<Up<'static>> {
        let mut state = self.state.lock();
        let revision = state.next_ready;
        state.next_ready = revision.checked_add(1).ok_or(ErrorKind::StreamProtocol)?;
        Ok(Up::Ready {
            credits: state.capacity.saturating_sub(state.runs.len()),
            revision,
            observed_assignments: state.assignments_seen,
        })
    }

    pub(crate) fn snapshot(&self) -> Vec<Uuid7> {
        self.state.lock().runs.keys().cloned().collect()
    }

    /// A new stream follows shutdown of the previous one. A worker either
    /// claimed its frame before this snapshot or will discard that frame.
    /// Ordinary heartbeats still report queued frames on their live stream.
    pub(crate) fn reconnecting(&self) -> Vec<Uuid7> {
        let state = self.state.lock();
        state
            .runs
            .iter()
            .filter_map(|(id, stop)| {
                if state.queued.contains(id) {
                    stop.cancel();
                    None
                } else {
                    Some(id.clone())
                }
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn assign(self: &Arc<Self>, run: Uuid7, cancelled: bool) -> Result<RunRegistration> {
        self.assign_lane(run, None, cancelled)
    }

    pub(crate) fn assign_lane(
        self: &Arc<Self>,
        run: Uuid7,
        lane: Option<Uuid7>,
        cancelled: bool,
    ) -> Result<RunRegistration> {
        let mut state = self.state.lock();
        if state.runs.contains_key(&run) {
            return Err(ErrorKind::StreamProtocol.into());
        }
        state.assignments_seen = state
            .assignments_seen
            .checked_add(1)
            .ok_or(ErrorKind::StreamProtocol)?;
        let stop = CancellationToken::new();
        if cancelled {
            stop.cancel();
        }
        state.queued.insert(run.clone());
        state.runs.insert(run.clone(), stop.clone());
        let mut woke = state.early_fold_waits.remove(&run);
        if let Some(lane_id) = lane {
            woke |= state.early_fold_waits.remove(&lane_id);
            state.lanes.insert(run.clone(), lane_id);
        }
        if woke {
            state.fold_waits.insert(run.clone());
        }
        drop(state);
        self.changed.notify_one();
        if woke {
            self.inbox_notify.notify_waiters();
        }
        Ok(RunRegistration {
            running: Arc::clone(self),
            run,
            stop,
        })
    }

    /// Trips `run`'s token, remembering it as stopped when the daemon said a
    /// person stopped it. False when no such run is registered.
    pub(crate) fn cancel(&self, run: &Uuid7, stopped: bool) -> bool {
        let stop = {
            let mut state = self.state.lock();
            let stop = state.runs.get(run).cloned();
            if stop.is_some() && stopped {
                state.stopped.insert(run.clone());
            }
            stop
        };
        stop.inspect(CancellationToken::cancel).is_some()
    }

    /// Whether the daemon stopped `run` while it was registered.
    pub(crate) fn stopped(&self, run: &Uuid7) -> bool {
        self.state.lock().stopped.contains(run)
    }

    /// Records that a foldable turn arrived for `lane_id` (matching any active run
    /// on that lane, or retained until `assign_lane` registers it).
    pub(crate) fn mark_inbox_ready(&self, lane_id: &Uuid7) {
        let mut state = self.state.lock();
        let matching: Vec<Uuid7> = state
            .lanes
            .iter()
            .filter(|(_, lane)| *lane == lane_id)
            .map(|(run, _)| run.clone())
            .collect();
        let mut woke = false;
        if !matching.is_empty() {
            state.fold_waits.extend(matching);
            woke = true;
        } else if state.runs.contains_key(lane_id) {
            state.fold_waits.insert(lane_id.clone());
            woke = true;
        } else {
            state.early_fold_waits.insert(lane_id.clone());
        }
        drop(state);
        if woke {
            self.inbox_notify.notify_waiters();
        }
    }

    /// Consumes a pending `InboxReady` wakeup for `run`.
    pub(crate) fn take_fold_waits(&self, run: &Uuid7) -> bool {
        self.state.lock().fold_waits.remove(run)
    }

    /// Waits cancel-safely until an `InboxReady` wakeup is pending for `run`.
    pub(crate) async fn wait_inbox_ready(&self, run: &Uuid7) {
        loop {
            let notified = self.inbox_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.state.lock().fold_waits.contains(run) {
                return;
            }
            notified.await;
        }
    }

    pub(crate) fn cancel_all(&self) {
        let stops: Vec<_> = self.state.lock().runs.values().cloned().collect();
        for stop in stops {
            stop.cancel();
        }
    }
}

/// Logs the host's bound holding its credits below `worker_count`: the
/// resource that made it, and what memory and disk each had and admit.
fn bounded(worker_count: usize, bound: AdmissionBound) {
    let AdmissionBound {
        sandboxes_max,
        memory,
        disk,
    } = bound;
    let bound_by: &str = bound.bound_by().into();
    let (mem_available_bytes, memory_overcommit) = (memory.available_bytes, memory.overcommit);
    let (disk_free_bytes, disk_overcommit) = (disk.available_bytes, disk.overcommit);
    let event = EVENT_CAPACITY_BOUNDED;
    tracing::info!(
        worker_count,
        sandboxes_max,
        bound_by,
        mem_available_bytes,
        memory_overcommit,
        disk_free_bytes,
        disk_overcommit,
        event
    );
}

#[derive(Debug)]
pub(crate) struct RunRegistration {
    running: Arc<Running>,
    pub(crate) run: Uuid7,
    pub(crate) stop: CancellationToken,
}

impl RunRegistration {
    /// Linearize taking the frame with the reconnect census. A queued frame
    /// from a closed stream will be recovered by the daemon.
    pub(crate) fn begin(&self, session: &CancellationToken) -> bool {
        let mut state = self.running.state.lock();
        !session.is_cancelled() && !self.stop.is_cancelled() && state.queued.remove(&self.run)
    }
}

impl Drop for RunRegistration {
    fn drop(&mut self) {
        let mut state = self.running.state.lock();
        state.queued.remove(&self.run);
        state.runs.remove(&self.run);
        state.lanes.remove(&self.run);
        state.stopped.remove(&self.run);
        state.fold_waits.remove(&self.run);
        drop(state);
        self.running.changed.notify_one();
    }
}

#[cfg(test)]
#[path = "running_tests.rs"]
mod tests;
