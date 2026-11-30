//! Committed fleet history, independent of runnable triggers and runner frames.

mod schedule;

use std::borrow::Cow;

use serde::Serialize;

pub use schedule::{ScheduleChange, ScheduleFire, ScheduleFireDescription, ScheduleSnapshot};

/// Facts committed with their owning mutation, for the fleet's private history.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FleetActivity<'a> {
    /// Access was saved, without claiming provider acceptance.
    AccessSaved {
        /// The credential name, never its value.
        service: Cow<'a, str>,
    },
    /// The fleet's workspace memory permissions changed.
    MemorySharingChanged {
        /// Whether the fleet may read workspace memories.
        read: bool,
        /// Whether it may publish workspace memories.
        publish: bool,
    },
    /// Stored schedule intent changed before external registration completes.
    ScheduleChanged {
        /// The committed kind of change.
        change: ScheduleChange,
        /// Display facts at the mutation's commit.
        #[serde(flatten)]
        schedule: ScheduleSnapshot<'a>,
    },
    /// Active registration was confirmed under the current sync claim.
    ScheduleRegistered {
        /// The confirmed schedule revision.
        #[serde(flatten)]
        schedule: ScheduleSnapshot<'a>,
    },
    /// Upstream registration was removed while the schedule remains stored.
    ScheduleUnregistered {
        /// The paused stored schedule.
        #[serde(flatten)]
        schedule: ScheduleSnapshot<'a>,
    },
    /// An upstream failure and its stored reason committed together.
    ScheduleSyncFailed {
        /// The schedule still requiring synchronization.
        #[serde(flatten)]
        schedule: ScheduleSnapshot<'a>,
        /// The stored safe refusal sentence, without a vendor response body.
        last_error: Cow<'a, str>,
    },
    /// Upstream removal was confirmed and the stored schedule was deleted.
    ScheduleRemoved {
        /// Retained display facts after deletion.
        #[serde(flatten)]
        schedule: ScheduleSnapshot<'a>,
    },
    /// An unregistered one-off missed its instant and was removed.
    ScheduleExpired {
        /// Retained display facts; this does not claim a fire occurred.
        #[serde(flatten)]
        schedule: ScheduleSnapshot<'a>,
    },
    /// A save was refused for its size. Told once per streak of refusals,
    /// since every later save is refused too while the excess stays.
    SaveRefusedForSize {
        /// Which save it was.
        scope: SaveScope,
        /// The unique new bytes the refused save would have uploaded.
        new_bytes: u64,
        /// The daemon's ceiling for that scope.
        ceiling_bytes: u64,
        /// The durable task a task save belongs to.
        #[serde(skip_serializing_if = "Option::is_none")]
        durable_task_id: Option<Cow<'a, str>>,
        /// When the streak's first save was refused.
        first_refused_at: Cow<'a, str>,
    },
    /// The first save that fits again after a streak of refused ones.
    SaveResumed {
        /// Which save it was.
        scope: SaveScope,
        /// The durable task a task save belongs to.
        #[serde(skip_serializing_if = "Option::is_none")]
        durable_task_id: Option<Cow<'a, str>>,
    },
}

/// Which save a size notice speaks of.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveScope {
    /// A turn's save.
    Turn,
    /// A task's retained base.
    TaskBase,
    /// A task's increment over its base.
    TaskIncrement,
}

impl SaveScope {
    /// The spelling the notice stores, which its history read matches.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Turn => "turn",
            Self::TaskBase => "task_base",
            Self::TaskIncrement => "task_increment",
        }
    }
}

/// The notice kinds a save's size can raise, as `FleetActivity` stores them.
pub const SAVE_REFUSED_FOR_SIZE: &str = "save_refused_for_size";
/// The notice that ends a streak of refused saves.
pub const SAVE_RESUMED: &str = "save_resumed";
