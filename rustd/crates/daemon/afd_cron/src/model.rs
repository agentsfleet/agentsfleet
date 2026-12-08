//! What a schedule IS: two closed vocabularies (`Source`, `DesiredStatus`) and
//! one row whose active clock state lives in `thread.timers` (`SQL-ONEFACT`).

use std::borrow::Cow;

use af_core::id::Uuid7;
use afd_api_wire::schedule::View;
use jiff::Timestamp;

/// The timezone a schedule that named none is interpreted in.
pub const DEFAULT_TIMEZONE: &str = "UTC";

/// Who asked for this schedule to exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Created through the schedules surface by a person.
    Api,
    /// Created by the fleet itself, through the run it was running under.
    Fleet,
}

impl Source {
    /// Every source, for the readers that walk them.
    pub const ALL: &'static [Self] = &[Self::Api, Self::Fleet];

    /// The word the column holds.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Fleet => "fleet",
        }
    }

    /// The source a stored word names, when this build knows one.
    #[must_use]
    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == stored)
    }
}

/// What the operator wants this schedule to be doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesiredStatus {
    /// Should fire on its expression via its active `thread.timers` row.
    Active,
    /// Should exist and not fire (zero active `thread.timers` rows).
    Paused,
}

impl DesiredStatus {
    /// Every intent, for the readers that walk them.
    pub const ALL: &'static [Self] = &[Self::Active, Self::Paused];

    /// The word the column holds.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
        }
    }

    /// The intent a stored word names, when this build knows one.
    #[must_use]
    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == stored)
    }

    /// Maps a caller's `paused` flag to intent.
    #[must_use]
    pub const fn of_paused(paused: bool) -> Self {
        if paused { Self::Paused } else { Self::Active }
    }

    /// Whether a schedule with this intent fires.
    #[must_use]
    pub const fn fires(self) -> bool {
        matches!(self, Self::Active)
    }
}

/// One stored schedule intent, joined with its active `thread.timers.fire_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    /// This schedule's own identity.
    pub schedule_id: Uuid7,
    /// The fleet a fire wakes.
    pub fleet_id: Uuid7,
    /// Who asked for it.
    pub source: Source,
    /// The five-field cron expression.
    pub cron: String,
    /// The IANA timezone name.
    pub timezone: String,
    /// What the fleet is asked to do when it fires.
    pub message: String,
    /// Whether it retires after its first fire.
    pub once: bool,
    /// When true, fires on the exact cron boundary without Blake3 jitter.
    pub exact_timing: bool,
    /// Optional cap on total recurring fires before stopping automatically.
    pub max_iterations: Option<i32>,
    /// Whether this schedule outlives its owning durable task.
    pub daemon: bool,
    /// What the operator wants.
    pub desired_status: DesiredStatus,
    /// Optimistic-concurrency version used for `ETag` / `If-Match`.
    pub resource_version: i64,
    /// When the row was written, on the database's clock.
    pub created_at: Timestamp,
    /// When it was last changed, on the database's clock.
    pub updated_at: Timestamp,
    /// Active `thread.timers.fire_at` when armed (`SQL-ONEFACT`).
    pub next_fire_at: Option<Timestamp>,
}

impl Schedule {
    /// Renders this row for the tenant and runner schedule surfaces at `now`.
    #[must_use]
    pub fn view(&self, now: Timestamp) -> View<'_> {
        let (run_state, next_run_at) = crate::run::upcoming(self, now);
        View {
            schedule_id: Cow::Borrowed(self.schedule_id.as_str()),
            fleet_id: Cow::Borrowed(self.fleet_id.as_str()),
            cron: Cow::Borrowed(&self.cron),
            timezone: Cow::Borrowed(&self.timezone),
            message: Cow::Borrowed(&self.message),
            source: Cow::Borrowed(self.source.as_str()),
            once: self.once,
            exact_timing: self.exact_timing,
            max_iterations: self.max_iterations,
            daemon: self.daemon,
            status: Cow::Borrowed(self.desired_status.as_str()),
            etag: self.etag(),
            description: crate::run::describe(&self.cron, &self.timezone),
            run_state,
            next_run_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    /// Strong version over the row's identity and its own counter.
    #[must_use]
    pub fn etag(&self) -> String {
        af_core::etag::compute(&[
            Some(self.schedule_id.as_str().as_bytes()),
            Some(&self.resource_version.to_be_bytes()),
        ])
    }
}
