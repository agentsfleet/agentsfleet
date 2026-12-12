//! host heartbeat clock and per-run deadline registry.
//!
//! One 15-second host heartbeat (`Up::Heartbeat`) extends the shared
//! `runner.connections` heartbeat for every active attempt on this runner; per-run
//! renewal batches are retired. When `Down::HeartbeatAck` advances the host heartbeat,
//! every registered attempt receives the new deadline; when `Down::HeartbeatAck`
//! stalls, each attempt self-fences before `heartbeat_expires_at - 9s`.

use std::sync::Arc;
use std::time::Duration;

use af_core::{error_code::ErrorCode, id::Uuid7};
use af_wire::protocol::RUNS_MAX;
use dashmap::{DashMap, mapref::entry::Entry};
use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::StreamHandle;
use crate::{Result, error::ErrorKind};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Renewed {
    HeartbeatExtended(Timestamp),
    Refused(ErrorCode),
}

struct Run {
    deadline: Arc<Mutex<Instant>>,
    updates: watch::Sender<Option<Renewed>>,
}

pub(crate) struct Renewals {
    runs: DashMap<Uuid7, Arc<Run>>,
    slots: Arc<Semaphore>,
    /// Most recent host-connection heartbeat deadline confirmed by `Down::Welcome` or `Down::HeartbeatAck`.
    host_heartbeat: Mutex<Option<Timestamp>>,
    /// Each round's wake for the host heartbeat loop.
    beat: Notify,
}

impl Default for Renewals {
    fn default() -> Self {
        Self {
            runs: DashMap::new(),
            slots: Arc::new(Semaphore::new(RUNS_MAX)),
            host_heartbeat: Mutex::new(None),
            beat: Notify::new(),
        }
    }
}

impl std::fmt::Debug for Renewals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renewals")
            .field("runs", &self.runs.len())
            .finish_non_exhaustive()
    }
}

impl Renewals {
    pub(crate) fn register(
        self: &Arc<Self>,
        run: &Uuid7,
        deadline: Instant,
    ) -> Result<Registration> {
        let host_heartbeat = self.host_heartbeat.lock();
        let initial = host_heartbeat.map(Renewed::HeartbeatExtended);
        let (updates, watching) = watch::channel(initial);
        let lifetime = self.insert(run, deadline, updates)?;
        drop(host_heartbeat);
        Ok(Registration {
            lifetime,
            updates: watching,
        })
    }

    fn insert(
        self: &Arc<Self>,
        run: &Uuid7,
        deadline: Instant,
        updates: watch::Sender<Option<Renewed>>,
    ) -> Result<Lifetime> {
        let slot = Arc::clone(&self.slots)
            .try_acquire_owned()
            .map_err(crate::error::stream_protocol)?;
        let deadline = Arc::new(Mutex::new(deadline));
        match self.runs.entry(run.clone()) {
            Entry::Occupied(_) => return Err(ErrorKind::StreamProtocol.into()),
            Entry::Vacant(entry) => {
                entry.insert(Arc::new(Run {
                    deadline: Arc::clone(&deadline),
                    updates,
                }));
            }
        }
        Ok(Lifetime {
            registry: Arc::clone(self),
            run: run.clone(),
            deadline,
            _slot: slot,
        })
    }

    /// Broadcasts a confirmed host-connection heartbeat extension to every active run.
    pub(crate) fn extend_host_heartbeat(&self, heartbeat_expires_at: Timestamp) {
        let mut current = self.host_heartbeat.lock();
        if current.is_some_and(|existing| existing >= heartbeat_expires_at) {
            return;
        }
        *current = Some(heartbeat_expires_at);
        let targets: Vec<Arc<Run>> = self
            .runs
            .iter()
            .map(|entry| Arc::clone(entry.value()))
            .collect();
        drop(current);
        for run in targets {
            run.updates
                .send_replace(Some(Renewed::HeartbeatExtended(heartbeat_expires_at)));
        }
    }

    /// Terminates one registered run with an authoritative daemon refusal code.
    pub(crate) fn refuse(&self, run_id: &Uuid7, code: ErrorCode) {
        if let Some(run) = self.runs.get(run_id).map(|entry| Arc::clone(entry.value())) {
            run.updates.send_replace(Some(Renewed::Refused(code)));
        }
    }

    /// Renewal owners and recovery read the same confirmed monotonic deadline.
    pub(crate) fn recovery_deadline(&self, budget: Instant) -> Instant {
        let deadlines: Vec<_> = self
            .runs
            .iter()
            .map(|entry| Arc::clone(&entry.deadline))
            .collect();
        deadlines
            .into_iter()
            .map(|deadline| *deadline.lock())
            .min()
            .map_or(budget, |deadline| budget.min(deadline))
    }

    /// The wake a round leaves for the host heartbeat loop.
    pub(crate) const fn beats(&self) -> &Notify {
        &self.beat
    }

    /// Identifiers of currently registered runs, for test rigs driving host heartbeats.
    #[cfg(test)]
    pub(crate) fn active_ids(&self) -> Vec<Uuid7> {
        self.runs.iter().map(|entry| entry.key().clone()).collect()
    }

    /// Drives the host-connection heartbeat heartbeat cadence advertised by `Down::Welcome`.
    /// A new or reconnected session triggers an immediate beat and then wakes the
    /// heartbeat loop every `session.interval` (default 15 seconds).
    pub(crate) async fn run(&self, handle: &StreamHandle, stop: CancellationToken) -> Result<()> {
        let mut sessions = handle.session.clone();
        let mut previous = sessions.borrow_and_update().clone();
        let mut due = previous
            .as_ref()
            .map(|session| (Instant::now() + session.interval, session.interval));
        loop {
            let round = tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                changed = sessions.changed() => {
                    if changed.is_err() { return Ok(()); }
                    let current = sessions.borrow_and_update().clone();
                    let unchanged = current.as_ref().zip(previous.as_ref())
                        .is_some_and(|(current, previous)| Arc::ptr_eq(current, previous));
                    let connected = current.as_ref()
                        .filter(|session| !session.stop.is_cancelled())
                        .map(|session| session.interval);
                    previous = current;
                    if unchanged { continue; }
                    let Some(interval) = connected else {
                        due = None;
                        continue;
                    };
                    interval
                }
                round = async {
                    match due {
                        Some((at, round)) => {
                            tokio::time::sleep_until(at).await;
                            round
                        }
                        None => std::future::pending().await,
                    }
                } => round,
            };
            let sent = Instant::now();
            self.beat.notify_one();
            due = Some((sent + round.max(Duration::from_secs(1)), round));
        }
    }
}

pub(crate) struct Registration {
    pub(crate) lifetime: Lifetime,
    pub(crate) updates: watch::Receiver<Option<Renewed>>,
}

/// One live run's authoritative self-fence deadline, released when execution ends.
pub(crate) struct Lifetime {
    registry: Arc<Renewals>,
    run: Uuid7,
    deadline: Arc<Mutex<Instant>>,
    _slot: OwnedSemaphorePermit,
}

impl Lifetime {
    pub(crate) fn deadline(&self) -> Instant {
        *self.deadline.lock()
    }
    pub(crate) fn extend(&self, deadline: Instant) {
        let mut current = self.deadline.lock();
        if deadline > *current {
            *current = deadline;
        }
    }
}

impl Drop for Lifetime {
    fn drop(&mut self) {
        self.registry.runs.remove(&self.run);
    }
}

#[cfg(test)]
mod tests;
