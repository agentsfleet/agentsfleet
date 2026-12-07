//! Per-destination delivery lanes under one in-flight ceiling.
//!
//! One lane per destination delivers serially while a global semaphore caps
//! total concurrent vendor calls (`max_in_flight_deliveries`). Each claimed
//! row renews on `claim_renew` inside `claim_ttl`; a lapsed or cancelled claim
//! stops immediately and releases its slot.

use std::sync::Arc;

use afd_db::Db;
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use tokio::sync::mpsc;
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use std::time::Duration;

use crate::delivery::{AbandonReason, CLAIM_RENEW, Claimed};
use crate::poster::{Attempt, Deliver, Posters, Verdict, deliver_with_policy};

mod claim;
mod dispatch;
mod limits;
mod retire;

pub use self::limits::Limits;

/// How many vendor calls may be in flight at once, across every lane.
pub const IN_FLIGHT_DELIVERIES: usize = 8;

/// How many jobs one lane holds before a dispatch to it waits.
pub const LANE_DEPTH: usize = 32;

/// The structured events this module emits, named once each (RULE UFS).
const EVENT_REQUEUED_AT_SHUTDOWN: &str = "outbound_delivery_requeued_at_shutdown";
const EVENT_DELIVERY_EXHAUSTED: &str = "outbound_delivery_exhausted";
const EVENT_DELIVERED: &str = "outbound_delivery_delivered";
const EVENT_STAMP_FAILED: &str = "outbound_delivery_stamp_failed";
const EVENT_ATTEMPT_COUNT_FAILED: &str = "outbound_delivery_attempt_failed";
const EVENT_RELEASE_FAILED: &str = "outbound_claim_release_failed";
const EVENT_RENEW_FAILED: &str = "outbound_claim_renew_failed";
const EVENT_CLAIM_LAPSED: &str = "outbound_claim_lapsed";

/// Where an answer goes: one provider's workspace.
///
/// The unit of ordering and of isolation. Two answers to one workspace must
/// arrive in order; two workspaces must not wait on each other.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Destination {
    provider: String,
    workspace_id: String,
}

impl Destination {
    /// The destination a job is addressed to.
    #[must_use]
    pub fn of(job: &Claimed) -> Self {
        Self {
            provider: job.outgoing.provider.clone(),
            workspace_id: job.outgoing.workspace_id.clone().into(),
        }
    }
}

/// A job as the lanes carry it: boxed, because the answer text is the bulk
/// of it and a channel moves the box, not the text.
type Job = Box<Claimed>;

/// The lanes, over one set of posters and the delivery ledger.
///
/// Cheap to clone: every clone shares the same lanes, ceiling and tracker.
#[derive(Debug)]
pub struct Lanes<S> {
    inner: Arc<Inner<S>>,
}

impl<S> Clone for Lanes<S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

#[derive(Debug)]
struct Inner<S> {
    retries: crate::retry::RetryPolicy,
    posters: Posters<S>,
    /// The delivery ledger, for stamping what a destination actually took.
    database: Db,
    permits: Semaphore,
    max_in_flight: usize,
    lane_depth: usize,
    /// Protects lane membership and publication against retirement. Capacity
    /// is reserved before taking a guard; no guard crosses an await.
    lanes: DashMap<Destination, mpsc::Sender<Job>>,
    tasks: TaskTracker,
    token: CancellationToken,
    /// How long a claim holds without renewal.
    claim_ttl: Duration,
    /// How often a delivery renews its claim.
    renew: Duration,
    /// Rung after every finished job: a lane's next row may now be claimable.
    finished: Notify,
    /// Jobs dispatched and not yet finished, which [`Lanes::room`] reads.
    /// The deliveries this replica holds, from dispatch until their lane finishes them:
    /// their count is the lanes' load, and the claim loop tells its own claims apart
    /// from another holder's by them. A row this replica takes again while its lapsed
    /// claim's job still runs is one entry; the first to finish clears it, and the
    /// count is one low until the other does.
    held: dashmap::DashSet<af_core::id::Uuid7>,
}

impl<S: Deliver + 'static> Lanes<S> {
    /// Lanes delivering through `posters`, stamping deliveries in
    /// `database`, and stopping on `token`.
    #[must_use]
    pub fn new(posters: Posters<S>, database: Db, token: CancellationToken) -> Self {
        Self::renewing_every(posters, database, token, CLAIM_RENEW)
    }

    /// [`Lanes::new`], renewing each delivery's claim every `renew`.
    #[must_use]
    pub fn renewing_every(
        posters: Posters<S>,
        database: Db,
        token: CancellationToken,
        renew: Duration,
    ) -> Self {
        Self::configured(
            posters,
            database,
            token,
            Limits {
                claim_renew: renew,
                ..Limits::default()
            },
            crate::retry::RetryPolicy::DEFAULT,
        )
    }

    /// Lanes with checked concurrency, claim lease and inline retry budgets.
    #[must_use]
    pub fn configured(
        posters: Posters<S>,
        database: Db,
        token: CancellationToken,
        limits: Limits,
        retries: crate::retry::RetryPolicy,
    ) -> Self {
        let max_in_flight = limits.max_in_flight_deliveries.max(1);
        let lane_depth = limits.lane_depth.max(1);
        Self {
            inner: Arc::new(Inner {
                retries,
                posters,
                database,
                permits: Semaphore::new(max_in_flight),
                max_in_flight,
                lane_depth,
                lanes: DashMap::new(),
                tasks: TaskTracker::new(),
                token,
                claim_ttl: limits.claim_ttl,
                renew: limits.claim_renew,
                finished: Notify::new(),
                held: dashmap::DashSet::new(),
            }),
        }
    }

    /// Resolves after the next job finishes, however it ended.
    pub async fn finished(&self) {
        self.inner.finished.notified().await;
    }

    /// How many more jobs the lanes can start at once: the delivery slots
    /// no dispatched, unfinished job holds.
    #[must_use]
    pub fn room(&self) -> usize {
        self.inner
            .max_in_flight
            .saturating_sub(self.inner.held.len())
    }

    /// The deliveries this replica holds right now.
    #[must_use]
    pub fn held(&self) -> Vec<af_core::id::Uuid7> {
        self.inner.held.iter().map(|id| id.key().clone()).collect()
    }

    /// How many lanes currently hold work.
    #[must_use]
    pub fn active(&self) -> usize {
        self.inner.lanes.len()
    }

    /// Waits for every lane to finish the job in hand and stop.
    ///
    /// Called after the token is cancelled, which is what makes it bounded:
    /// no lane starts another job once it is, and none starts another retry.
    pub async fn drain(self) {
        self.inner.tasks.close();
        self.inner.tasks.wait().await;
    }
}

impl<S: Deliver + 'static> Inner<S> {
    /// The sender for `destination`'s lane, spawning the lane if it has none.
    ///
    /// The entry holds its shard across the look and the insert, so two
    /// dispatches to one new destination spawn one lane rather than two —
    /// the check-then-act a `get` followed by an `insert` would not give.
    fn lane_for(self: &Arc<Self>, destination: &Destination) -> mpsc::Sender<Job> {
        match self.lanes.entry(destination.clone()) {
            Entry::Occupied(lane) => lane.get().clone(),
            Entry::Vacant(slot) => {
                let (sender, receiver) = mpsc::channel(self.lane_depth);
                self.tasks
                    .spawn(Arc::clone(self).run_lane(destination.clone(), receiver));
                slot.insert(sender).clone()
            }
        }
    }

    /// A job a lane took has ended, however it ended: its slot is free again,
    /// then the worker hears, so the room it reads already counts the slot.
    fn done(&self, job: &Claimed) {
        self.held.remove(&job.id);
        self.finished.notify_one();
    }

    /// One delivery cycle of a claimed job.
    ///
    /// # The cycle is counted before it is run
    ///
    /// The count is recorded first, while failure is still one of the endings.
    /// Counting after a verdict would mean counting only the verdicts that
    /// reached the counter, which is how `attempt_count` came to hold a tally
    /// of successes: the destination that refuses an answer forever is the row
    /// worth finding, and it is the one a success counter never records.
    async fn deliver(&self, job: &Claimed) {
        // A row naming no connector this build knows has no poster to try.
        if afd_connector::Provider::parse(&job.outgoing.provider).is_none() {
            crate::abandon::delivery(&self.database, job, AbandonReason::Unaddressable).await;
            return;
        }
        let attempts = match crate::delivery::count_attempt_with_ttl(
            &self.database,
            job,
            self.claim_ttl,
        )
        .await
        {
            Ok(Some(counted)) => Some(counted),
            // Another holder took the row: posting it now would send the
            // answer twice, or beside a later answer to the same workspace.
            Ok(None) => {
                Self::lapsed(job, "count");
                return;
            }
            // The answer is owed to a person and the count is bookkeeping, so
            // an unanswered count is reported and the delivery goes ahead;
            // the renewals below still stop it before its claim can lapse.
            Err(failure) => {
                crate::worker::report(EVENT_ATTEMPT_COUNT_FAILED, &failure);
                None
            }
        };
        let opening = Attempt::opening(attempts);
        let verdict = tokio::select! {
            verdict = deliver_with_policy(&self.posters, &job.outgoing, &self.token, opening, self.retries) => Ok(verdict),
            lost = self.renewing(job) => Err(lost),
        };
        let verdict = match verdict {
            Ok(verdict) => verdict,
            // The claim lapsed, or may have: another holder may be posting it.
            Err(lost) => {
                Self::lapsed(job, lost);
                return;
            }
        };
        match verdict {
            Verdict::Delivered => self.stamp_delivered(job, attempts).await,
            Verdict::Permanent => {
                crate::abandon::delivery(&self.database, job, AbandonReason::Refused).await;
            }
            Verdict::Retryable => self.fail(job, attempts).await,
        }
    }

    /// Records that a destination took this answer.
    ///
    /// A failure here leaves the row claimed and unstamped; the claim lapses
    /// and the next holder posts it again. That costs a duplicate message in a
    /// thread; the opposite error — marking delivered what was not — loses the
    /// answer silently.
    async fn stamp_delivered(&self, job: &Claimed, attempts: Option<i64>) {
        match crate::delivery::stamp_delivered(&self.database, job).await {
            Ok(true) => {}
            Ok(false) => {
                Self::lapsed(job, "stamp");
                return;
            }
            Err(failure) => {
                crate::worker::report(EVENT_STAMP_FAILED, &failure);
                return;
            }
        }
        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let provider = job.outgoing.provider.as_str();
        let fleet_id = job.outgoing.fleet_id.as_str();
        // The turn this answer belongs to. Every other layer stamps it, and a
        // delivery line that names only the fleet cannot be joined back to the
        // turn a reader is tracing — nor tell two turns of one fleet apart.
        let agentsfleet_turn_id = job.outgoing.turn_id.as_str();
        {
            let event = &EVENT_DELIVERED;
            tracing::debug!(provider, fleet_id, agentsfleet_turn_id, attempts, event);
        };
    }
}
