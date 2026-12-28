//! What a run is seeded with.
//!
//! The fleet's own entries spend [`LOAD_WINDOW_BYTES`] under the window's
//! rule; a granted reader's shared entries then spend [`LOAD_SHARED_BYTES`],
//! newest first, each naming the fleet that wrote it.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::memory::{
    LOAD_SHARED_BYTES, LOAD_WINDOW_BYTES, MemoryDelta, MemoryLoadResponse, SharedMemory,
};
use afd_api_wire::fleet::MemoryAccess;
use afd_db::Db;
use sqlx::PgConnection;

use crate::access::Access;
use crate::error::Result;
use crate::memories::Memories;
use crate::postgres::{PgStore, WindowEntry};
use crate::record::{Owner, Record};
use crate::window::{self, Window};

/// A run was seeded with a memory window.
const EVENT_LOADED: &str = "memory_loaded";

impl Memories {
    /// Whether this memory store reads through the same underlying connection pool as `pool`.
    #[must_use]
    pub fn uses_pool(&self, pool: &Db) -> bool {
        self.store().database.same_pool(pool)
    }

    /// The window that seeds one run of `fleet`.
    ///
    /// # Errors
    /// Refuses a fleet that is gone and reports a store that would not answer.
    pub async fn load(&self, fleet: &Uuid7) -> Result<MemoryLoadResponse<'static>> {
        let Access { workspace, grants } = self.access(fleet).await?;
        self.load_scoped(fleet, &workspace, grants).await
    }

    /// The window that seeds one run of `fleet`, under the workspace and grants
    /// a statement in the caller's pass already read.
    ///
    /// The run path's assignment returns both memory flags beside the fleet's
    /// workspace, so the window follows a grant change on the next run with
    /// no read of its own and no cache to go stale.
    ///
    /// # Errors
    /// Reports a store that would not answer.
    pub async fn load_scoped(
        &self,
        fleet: &Uuid7,
        workspace: &Uuid7,
        grants: MemoryAccess,
    ) -> Result<MemoryLoadResponse<'static>> {
        let mut connection = self.store().database.acquire().await?;
        Self::load_scoped_on(&mut connection, fleet, workspace, grants).await
    }

    /// As [`Self::load_scoped`], reusing a caller-held connection on the same pool.
    ///
    /// # Errors
    /// Reports a store that would not answer.
    pub async fn load_scoped_on(
        connection: &mut PgConnection,
        fleet: &Uuid7,
        workspace: &Uuid7,
        grants: MemoryAccess,
    ) -> Result<MemoryLoadResponse<'static>> {
        let owner = Owner { workspace, fleet };
        let entries = PgStore::window_named_on(connection, owner, grants.read).await?;
        Ok(Self::assemble_window(fleet, grants, entries))
    }

    /// Assembles ordered `memory.window(...)` entries into a run's [`MemoryLoadResponse`],
    /// enforcing [`LOAD_WINDOW_BYTES`], [`LOAD_SHARED_BYTES`], and emitting [`EVENT_LOADED`].
    #[must_use]
    pub fn assemble_window(
        fleet: &Uuid7,
        grants: MemoryAccess,
        entries: Vec<WindowEntry>,
    ) -> MemoryLoadResponse<'static> {
        let (own, mut shared) = partition_window_entries(fleet, entries);
        let held = own.len();
        let Window { kept, dropped } = window::select(
            own.into_iter().map(Record::into_delta).collect(),
            LOAD_WINDOW_BYTES,
        );
        shared.truncate(window::prefix_within(
            shared.iter().map(SharedMemory::bytes),
            LOAD_SHARED_BYTES,
        ));
        log_window_loaded(fleet, held, kept.len(), &dropped, shared.len());
        MemoryLoadResponse {
            memory: kept,
            shared,
            publish: grants.publish,
        }
    }
}

fn partition_window_entries(
    fleet: &Uuid7,
    entries: Vec<WindowEntry>,
) -> (Vec<Record>, Vec<SharedMemory<'static>>) {
    let mut own = Vec::new();
    let mut shared = Vec::new();
    for entry in entries {
        if entry.record.written_by(fleet) {
            own.push(entry.record);
        } else {
            shared.push(SharedMemory {
                writer_fleet_name: Cow::Owned(entry.writer_fleet_name),
                writer_fleet_id: Cow::Owned(entry.record.fleet.as_str().to_owned()),
                updated_at: entry.record.updated_at,
                key: Cow::Owned(entry.record.key),
                content: Cow::Owned(entry.record.content),
                category: Cow::Owned(entry.record.category),
            });
        }
    }
    (own, shared)
}

fn log_window_loaded(
    fleet: &Uuid7,
    held: usize,
    loaded: usize,
    dropped_entries: &[MemoryDelta<'_>],
    shared_count: usize,
) {
    // Hoisted for the `log` bridge's duplicated field expressions. The
    // content is never logged — only the tallies and the scope.
    let fleet_id = fleet.as_str();
    let dropped_count = dropped_entries.len();
    let dropped_bytes = window::total_bytes(dropped_entries);
    let (dropped, shared, event, message) = (
        &dropped_count,
        &shared_count,
        &EVENT_LOADED,
        format_args!("a run was seeded with its memory window; the rest stays durable"),
    );
    tracing::debug!(
        message,
        fleet_id,
        held,
        loaded,
        dropped,
        dropped_bytes,
        shared,
        event
    );
}

#[cfg(test)]
#[path = "assemble_window_tests.rs"]
mod tests;
