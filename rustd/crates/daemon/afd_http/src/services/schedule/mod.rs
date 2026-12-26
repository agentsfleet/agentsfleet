//! The seam the schedules surface and timer verbs act through.
//!
//! Every write commits `fleet.schedules` and `loops.timers` in one PostgreSQL
//! transaction and emits a best-effort post-commit `af.timers.wake` hint on
//! Core NATS.

use af_core::id::Uuid7;
use af_core::paging::{Walk, Walked};
use af_crypto::entropy::Entropy;
use afd_cron::{
    Change, EditRequest, Fire, FireTarget, Fired, NewSchedule, NewTimer, Refused,
    Result as CronResult, Schedule, Schedules, Timer, TimerStore,
};
use afd_db::Precondition;
use jiff::Timestamp;

/// Everything the schedules surface and runner timer verbs act through.
pub trait FleetSchedules: Send + Sync + std::fmt::Debug + 'static {
    /// Conditionally edits schedule intent and syncs its timer row in one transaction.
    ///
    /// # Errors
    /// Preserves hidden, stale, and invalid refusals from the store.
    fn edit(
        &self,
        request: EditRequest<'_>,
        now: Timestamp,
    ) -> impl Future<Output = CronResult<Schedule>> + Send;

    /// One page of this fleet's schedules, oldest first.
    ///
    /// # Errors
    /// Reports a datastore that would not answer or a row this build cannot read.
    fn list(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        walk: &Walk,
    ) -> impl Future<Output = CronResult<Walked<Schedule>>> + Send;

    /// One schedule of this fleet's.
    ///
    /// # Errors
    /// As [`Self::list`]. A schedule belonging to another fleet, or to a fleet
    /// outside `workspace`, is `Ok(None)`.
    fn one(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
    ) -> impl Future<Output = CronResult<Option<Schedule>>> + Send;

    /// Creates a schedule and its backing PostgreSQL timer in one transaction.
    ///
    /// # Errors
    /// As [`Self::list`]. A bound the operator hit is `Ok(Err(..))`.
    fn create(
        &self,
        workspace: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
    ) -> impl Future<Output = CronResult<Result<Schedule, Refused>>> + Send;

    /// Applies a change and updates the backing PostgreSQL timer in one transaction.
    ///
    /// # Errors
    /// As [`Self::list`].
    fn change(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
    ) -> impl Future<Output = CronResult<Option<Schedule>>> + Send;

    /// Deletes a schedule and cascades its backing timers in one transaction.
    ///
    /// # Errors
    /// As [`Self::list`].
    fn delete(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        schedule: &Uuid7,
    ) -> impl Future<Output = CronResult<bool>> + Send;

    /// [`Self::create`] for a fleet, under the run `guard` proved on the
    /// write's own transaction, keyed idempotently by `schedule`.
    ///
    /// # Errors
    /// As [`Self::create`]. A run that no longer holds returns `Ok(Err(Refused::Unheld))`.
    fn create_guarded(
        &self,
        workspace: &Uuid7,
        schedule: &Uuid7,
        new: NewSchedule<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<Schedule, Refused>>> + Send;

    /// [`Self::change`] for a fleet, under the run `guard` proved on the
    /// write's own transaction.
    ///
    /// # Errors
    /// As [`Self::change`]. A run that no longer holds returns `Ok(Err(Refused::Unheld))`.
    fn change_guarded(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        change: Change<'_>,
        now: Timestamp,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<Option<Schedule>, Refused>>> + Send;

    /// Deletes a fleet's schedule under the run `guard` proved on the write's transaction.
    ///
    /// # Errors
    /// As [`Self::delete`]. A run that no longer holds returns `Ok(Err(Refused::Unheld))`.
    fn delete_guarded(
        &self,
        fleet: &Uuid7,
        schedule: &Uuid7,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<bool, Refused>>> + Send;

    /// What a fire resolves to.
    ///
    /// # Errors
    /// As [`Self::list`].
    fn fire_target(
        &self,
        schedule: &Uuid7,
    ) -> impl Future<Output = CronResult<Option<FireTarget>>> + Send;

    /// Appends one fire, at most once however often it arrives, and deletes a
    /// `once` schedule once its fire is admitted.
    ///
    /// # Errors
    /// Reports a ledger or store failure.
    fn fire(
        &self,
        schedule: &Uuid7,
        target: &FireTarget,
        message_id: &str,
        now: Timestamp,
    ) -> impl Future<Output = CronResult<Fired>> + Send;

    /// Creates a PostgreSQL timer under the run `guard`, committing before
    /// publishing a best-effort `af.timers.wake` hint.
    ///
    /// # Errors
    /// Propagates datastore or entropy errors. A superseded run fence returns `Ok(Err(Refused::Unheld))`.
    fn create_timer_guarded(
        &self,
        new: NewTimer<'_>,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<Timer, Refused>>> + Send;

    /// One page of the active user-visible (`one_shot`, `cron`) timers of
    /// `fleet`, the next to fire first.
    ///
    /// # Errors
    /// Propagates datastore errors.
    fn list_timers(
        &self,
        fleet: &Uuid7,
        walk: &Walk,
    ) -> impl Future<Output = CronResult<Walked<Timer>>> + Send;

    /// Cancels an active user-visible timer owned by `fleet`.
    ///
    /// # Errors
    /// Propagates datastore errors.
    fn cancel_timer(
        &self,
        fleet: &Uuid7,
        timer: &Uuid7,
    ) -> impl Future<Output = CronResult<bool>> + Send;

    /// Cancels an active user-visible timer owned by `fleet` under the run `guard`.
    ///
    /// # Errors
    /// Propagates datastore failures. A superseded run fence returns `Ok(Err(Refused::Unheld))`.
    fn cancel_timer_guarded(
        &self,
        fleet: &Uuid7,
        timer: &Uuid7,
        guard: &dyn Precondition,
    ) -> impl Future<Output = CronResult<Result<bool, Refused>>> + Send;
}

mod guarded;
mod plane;

/// The native schedule store and turn appender, as one value.
#[derive(Debug, Clone)]
pub struct SchedulePlane {
    /// The native PostgreSQL schedule store.
    store: Schedules,
    /// Where a fire is appended as a turn.
    fire: Fire,
    /// Shared entropy source for timer minting.
    entropy: Entropy,
}

impl SchedulePlane {
    /// Binds the plane to a native schedule store, a turn appender, and an entropy source.
    #[must_use]
    pub const fn new(store: Schedules, fire: Fire, entropy: Entropy) -> Self {
        Self {
            store,
            fire,
            entropy,
        }
    }

    /// The underlying schedule store.
    #[must_use]
    pub const fn store(&self) -> &Schedules {
        &self.store
    }

    /// Durable timer store sharing this plane's pool, bus, and entropy.
    #[must_use]
    pub fn timers(&self) -> TimerStore {
        TimerStore::new(
            self.store.database().clone(),
            self.fire.turns().streams(),
            self.entropy.clone(),
        )
    }
}
