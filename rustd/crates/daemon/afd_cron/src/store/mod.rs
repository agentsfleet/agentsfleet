//! The schedule table's reads and writes, and the fence that serialises them.
//!
//! # Every mutation leaves the row CLAIMED
//!
//! A create, an edit and a `:sync` all end with `sync_status = syncing`, a
//! token, and a run. That is not bookkeeping: the caller is expected to go and
//! talk to the external scheduler next, and the claim is what stops a second
//! caller doing the same thing at the same time. The pair to every claim is a
//! finalize, which releases the fence and records whether the push worked.
//!
//! A caller that claims and then dies leaves a run that expires. The next
//! claim takes the row because the fence predicate admits a run in the past —
//! which is why the run exists rather than a plain "held" flag, and why a
//! crashed syncer costs a run window rather than a stuck schedule.
//!
//! # Absent is `Ok(None)`, not an error
//!
//! Reads hide foreign rows with `Ok(None)`. Conditional edits return typed
//! refusals carrying a current tag or state; neither can disclose a foreign row.

use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;

use crate::error::Result;

mod admit;
mod complete;
mod create;
mod decode;
mod edit;
mod fence;
mod fire_at;
mod guarded;
mod health;
pub(crate) mod history;
mod input;
mod owner;
mod read;
pub(crate) mod refused;
mod release;
mod target;

pub use self::edit::EditRequest;
pub use self::input::{Change, FireTarget, NewSchedule};
pub use self::refused::Refused;

/// The context a failed read reports under.
const CONTEXT_READ: &str = "read a schedule";

/// The context a failed write reports under.
const CONTEXT_WRITE: &str = "write a schedule";

/// How long a syncer's hold on a row lasts before another may take it.
///
/// Long enough for an upstream round trip and its retries, short enough that a
/// syncer killed mid-push does not strand a schedule for a person watching the
/// list. Bound as an `interval` and added to `clock_timestamp()`, so the
/// deadline is on the database's clock, the one the fence predicate reads.
pub const SYNC_RUN: Duration = Duration::from_secs(30);

/// The schedules table, over an already-connected pool.
///
/// Cheap to clone: [`Db`] is a handle over a shared pool.
#[derive(Debug, Clone)]
pub struct Schedules {
    /// Where every statement here runs.
    database: Db,
    /// Where a new schedule's identifier comes from.
    ///
    /// Held rather than taken per call for the reason `afd_admin::Models` holds
    /// one: the source is chosen by the binary, and a suite drives the mocked
    /// one so a created row's identifier is a fact a test can name.
    entropy: Entropy,
    /// Existing live tails, notified only after durable history commits.
    streams: Option<afd_turns::view::activity::Notices>,
    /// How long a syncer's hold on a row lasts before another may take it.
    sync_fence: Duration,
}

impl Schedules {
    /// Binds the store to an already-connected pool.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self {
            database,
            entropy,
            streams: None,
            sync_fence: SYNC_RUN,
        }
    }

    /// Overrides the sync fence duration (defaults to [`SYNC_RUN`]).
    #[must_use]
    pub const fn with_sync_fence(mut self, sync_fence: Duration) -> Self {
        self.sync_fence = sync_fence;
        self
    }

    /// Shares the existing history publisher with ordinary schedule mutations.
    #[must_use]
    pub fn with_activity_notices(mut self, notices: afd_turns::view::activity::Notices) -> Self {
        self.streams = Some(notices);
        self
    }

    /// A new schedule's identifier, ordered by the instant it was minted.
    ///
    /// `afd_admin::Models::mint`'s shape: the instant leads so rows sort by
    /// creation without a second column, and the entropy is what makes two
    /// minted in the same millisecond distinct.
    pub(crate) fn mint(&self, now: Timestamp) -> Result<Uuid7> {
        Ok(self.entropy.uuid7(now)?)
    }
}
