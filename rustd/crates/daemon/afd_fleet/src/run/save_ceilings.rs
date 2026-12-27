//! The most new content one save may upload, by what is being saved, and the
//! notices that tell a fleet's owner a save was refused for its size.

use af_core::id::Uuid7;
use afd_api_wire::activity::SaveScope;
use afd_turns::view::activity::{Announcement, SaveSize, record_save_refused, record_save_resumed};
use sqlx::PgConnection;

use crate::{Result, error::query};

const GIB: u64 = 1024 * 1024 * 1024;

/// A turn save's ceiling on new bytes: Indy's number (Nov 28, 2026).
// limit: FS06
pub const TURN_SAVE_CEILING_BYTES: u64 = 16 * GIB;
/// A task's base save's ceiling on new bytes: Indy's number (Nov 28, 2026).
// limit: FS06
pub const TASK_BASE_SAVE_CEILING_BYTES: u64 = 16 * GIB;
/// A task increment's ceiling on new bytes: matches the 16 GiB turn and base ceilings.
// limit: FS06
pub const TASK_INCREMENT_SAVE_CEILING_BYTES: u64 = 16 * GIB;

/// The deployment's `[checkpoint]` ceilings, one per kind of save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveCeilings {
    /// New bytes one turn save uploads.
    pub turn: u64,
    /// New bytes a task's base uploads.
    pub task_base: u64,
    /// New bytes one task increment uploads.
    pub task_increment: u64,
}

impl Default for SaveCeilings {
    fn default() -> Self {
        Self {
            turn: TURN_SAVE_CEILING_BYTES,
            task_base: TASK_BASE_SAVE_CEILING_BYTES,
            task_increment: TASK_INCREMENT_SAVE_CEILING_BYTES,
        }
    }
}

impl SaveCeilings {
    /// The ceiling for `scope`.
    #[must_use]
    pub const fn of(&self, scope: SaveScope) -> u64 {
        match scope {
            SaveScope::Turn => self.turn,
            SaveScope::TaskBase => self.task_base,
            SaveScope::TaskIncrement => self.task_increment,
        }
    }
}

/// A save whose registered chunks would carry it past its ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Oversize {
    /// The new bytes the save would upload with this registration.
    pub new_bytes: u64,
    /// The ceiling they pass.
    pub ceiling_bytes: u64,
}

/// The oversize when a save that already charged `uploaded` bytes charges
/// `adding` more past `ceiling`. Only chunks the daemon must presign are
/// charged: a chunk the workspace already stores costs the save nothing.
#[must_use]
pub(crate) fn past(uploaded: i64, adding: i64, ceiling_bytes: u64) -> Option<Oversize> {
    // Both are sums of stored sizes, never negative; a sum past `i64` is past
    // every ceiling.
    let new_bytes = uploaded
        .checked_add(adding)
        .map_or(u64::MAX, |sum| u64::try_from(sum).unwrap_or_default());
    (new_bytes > ceiling_bytes).then_some(Oversize {
        new_bytes,
        ceiling_bytes,
    })
}

/// Whose save it is, for the notices it can raise.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Saver<'a> {
    pub workspace: &'a Uuid7,
    pub fleet: &'a Uuid7,
    pub scope: SaveScope,
    pub task: Option<&'a Uuid7>,
}

impl Saver<'_> {
    /// Records the refusal on the caller's transaction, once per streak.
    pub(crate) async fn refused(
        &self,
        connection: &mut PgConnection,
        Oversize {
            new_bytes,
            ceiling_bytes,
        }: Oversize,
    ) -> Result<Announcement> {
        record_save_refused(
            connection,
            self.workspace,
            self.fleet,
            SaveSize {
                scope: self.scope,
                task: self.task,
                new_bytes,
                ceiling_bytes,
            },
        )
        .await
        .map_err(query("record a save refused for its size"))
    }

    /// Records that a save fit again, when a refused streak was open.
    pub(crate) async fn resumed(&self, connection: &mut PgConnection) -> Result<Announcement> {
        record_save_resumed(
            connection,
            self.workspace,
            self.fleet,
            self.scope,
            self.task,
        )
        .await
        .map_err(query("record a save resumed after a refusal for size"))
    }
}
