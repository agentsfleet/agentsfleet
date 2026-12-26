//! The handle `agentsfleetd` holds once: every memory verb, and the grants
//! each enforces.
//!
//! ```text
//!   run plane ─┐
//!   runner route ├─► Memories ─► grants ─► PgStore
//!   tenant route ┘   (fleet.fleets)
//! ```

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_observability::producers::memory;
use af_wire::memory::MemoryDelta;
use afd_api_wire::fleet::{MemoryAccess, MemoryAccessRequest};
use afd_db::Db;
use jiff::Timestamp;
use sqlx::Acquire as _;
use tokio::sync::Notify;

use crate::access::{Access, Directory};
use crate::admit::admit;
use crate::backend::MemoryBackend;
use crate::error::{Result, entry_not_found, fleet_not_found};
use crate::page::{After, View};
use crate::postgres::PgStore;
use crate::record::{Owner, Record};

/// How long a lookup waits for the provider before Postgres answers it alone.
/// The runner gives up on the whole call after 20 s.
// limit: ME01
pub const DEFAULT_RECALL_TIMEOUT: Duration = Duration::from_secs(12);

/// An admin changed a fleet's shared-memory grants.
const EVENT_ACCESS_CHANGED: &str = "memory_access_changed";

/// Every memory verb `agentsfleetd` serves.
///
/// Cheap to clone: one `Arc` (`M-SERVICES-CLONE`), so the run plane and both
/// route families share one store and one grant directory.
#[derive(Debug, Clone)]
pub struct Memories {
    inner: Arc<Inner>,
    activity_streams: Option<afd_turns::view::activity::Notices>,
}

#[derive(Debug)]
struct Inner {
    directory: Directory,
    store: PgStore,
    entropy: Entropy,
    backend: Option<Arc<dyn MemoryBackend>>,
    recall_timeout: Duration,
    ingest_wake: Arc<Notify>,
    bus: Option<afd_bus::Handle>,
}

/// What one capture wrote, and what it declined to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Captured {
    /// Entries upserted.
    pub stored: usize,
    /// Entries refused for shape, and shares from a fleet that may not publish.
    pub skipped: usize,
    /// Of `skipped`, the shares refused for want of the publish grant.
    pub unpublished: usize,
    /// Rows the retention sweep removed.
    pub swept: u64,
}

impl Captured {
    /// Records what this capture stored and what it would not.
    pub fn record(&self) {
        let count = |size: usize| u64::try_from(size).unwrap_or(u64::MAX);
        memory::captured(count(self.stored));
        memory::capture_skipped(count(self.skipped));
    }
}

impl Memories {
    /// Every workspace's memory in Postgres, through `database`.
    #[must_use]
    pub fn new(database: Db, entropy: Entropy) -> Self {
        Self {
            activity_streams: None,
            inner: Arc::new(Inner {
                store: PgStore::new(database.clone(), entropy.clone()),
                directory: Directory::new(database),
                entropy,
                backend: None,
                recall_timeout: DEFAULT_RECALL_TIMEOUT,
                ingest_wake: Arc::new(Notify::new()),
                bus: None,
            }),
        }
    }

    pub(crate) fn replace_backend(
        self,
        backend: Arc<dyn MemoryBackend>,
        recall_timeout: Duration,
    ) -> Self {
        let prev = &self.inner;
        Self {
            activity_streams: self.activity_streams,
            inner: Arc::new(Inner {
                directory: prev.directory.clone(),
                store: prev.store.clone(),
                entropy: prev.entropy.clone(),
                backend: Some(backend),
                recall_timeout,
                ingest_wake: Arc::clone(&prev.ingest_wake),
                bus: prev.bus.clone(),
            }),
        }
    }

    /// Attaches the NATS bus handle for cross-replica `af.memory.ingest.wake` hints.
    #[must_use]
    pub fn with_bus(self, bus: afd_bus::Handle) -> Self {
        let prev = &self.inner;
        Self {
            activity_streams: self.activity_streams,
            inner: Arc::new(Inner {
                directory: prev.directory.clone(),
                store: prev.store.clone(),
                entropy: prev.entropy.clone(),
                backend: prev.backend.clone(),
                recall_timeout: prev.recall_timeout,
                ingest_wake: Arc::clone(&prev.ingest_wake),
                bus: Some(bus),
            }),
        }
    }

    pub(crate) fn wake_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.inner.ingest_wake)
    }

    pub(crate) fn bus_handle(&self) -> Option<&afd_bus::Handle> {
        self.inner.bus.as_ref()
    }

    pub(crate) fn backend_handle(&self) -> Option<Arc<dyn MemoryBackend>> {
        self.inner.backend.as_ref().map(Arc::clone)
    }

    pub(crate) fn entropy(&self) -> &Entropy {
        &self.inner.entropy
    }

    pub(crate) fn recall_timeout(&self) -> Duration {
        self.inner.recall_timeout
    }

    /// Enables best-effort history notifications after changed grants commit.
    #[must_use]
    pub fn with_activity_notices(mut self, notices: afd_turns::view::activity::Notices) -> Self {
        self.activity_streams = Some(notices);
        self
    }

    pub(crate) fn store(&self) -> &PgStore {
        &self.inner.store
    }

    pub(crate) fn directory(&self) -> &Directory {
        &self.inner.directory
    }

    /// `fleet`'s workspace and grants, or the refusal for a fleet that is gone.
    pub(crate) async fn access(&self, fleet: &Uuid7) -> Result<Access> {
        self.directory()
            .of(fleet)
            .await?
            .ok_or_else(fleet_not_found)
    }

    /// As [`Self::access`], refusing a fleet `workspace` does not hold with the
    /// same answer as one that does not exist.
    async fn access_in(&self, workspace: &Uuid7, fleet: &Uuid7) -> Result<Access> {
        Some(self.access(fleet).await?)
            .filter(|access| &access.workspace == workspace)
            .ok_or_else(fleet_not_found)
    }

    /// Persist what one run learned, and sweep the fleet's expired notes.
    ///
    /// # Errors
    /// Refuses a fleet that is gone and reports a store that would not take
    /// the write. A delta refused for its shape, or a share from a fleet that
    /// may not publish, is counted rather than refused.
    pub async fn capture(
        &self,
        fleet: &Uuid7,
        deltas: &[MemoryDelta<'_>],
        now: Timestamp,
    ) -> Result<Captured> {
        let captured = self.capture_counted(fleet, deltas, now).await;
        match captured {
            Ok(ref counted) => counted.record(),
            Err(ref _refused) => memory::push_failed(),
        }
        captured
    }

    async fn capture_counted(
        &self,
        fleet: &Uuid7,
        deltas: &[MemoryDelta<'_>],
        now: Timestamp,
    ) -> Result<Captured> {
        let mut connection = self.store().database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(crate::error::query("begin memory capture"))?;
        let captured = self.capture_on(&mut tx, fleet, deltas, now).await?;
        tx.commit()
            .await
            .map_err(crate::error::query("commit memory capture"))?;
        Ok(captured)
    }

    /// Locks `fleet`'s grants for a capture transaction and returns its access,
    /// or `None` when the fleet no longer exists.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn lock_capture_on(
        connection: &mut sqlx::PgConnection,
        fleet: &Uuid7,
    ) -> Result<Option<Access>> {
        Directory::lock_capture_optional(connection, fleet).await
    }

    /// Writes on the caller's transaction, locking grants until its commit.
    ///
    /// The transaction starts under the API role and resumes that role after writing.
    ///
    /// # Errors
    /// Refuses missing fleets and database failures. The caller must roll back on failure.
    pub async fn capture_on(
        &self,
        connection: &mut sqlx::PgConnection,
        fleet: &Uuid7,
        deltas: &[MemoryDelta<'_>],
        now: Timestamp,
    ) -> Result<Captured> {
        let access = Directory::lock_capture_on(connection, fleet).await?;
        self.capture_with_access_on(connection, fleet, &access, deltas, now)
            .await
    }

    /// Writes on a transaction that already locked `fleet`'s grants via
    /// [`Self::lock_capture_on`], avoiding a second fleet row lock.
    ///
    /// # Errors
    /// Reports database failures. The caller must roll back on failure.
    pub async fn capture_with_access_on(
        &self,
        connection: &mut sqlx::PgConnection,
        fleet: &Uuid7,
        access: &Access,
        deltas: &[MemoryDelta<'_>],
        now: Timestamp,
    ) -> Result<Captured> {
        let admitted = admit(deltas, access.grants.publish);
        let owner = Owner {
            workspace: &access.workspace,
            fleet,
        };
        let entries = admitted.entries.as_slice();
        let housekept = self
            .store()
            .upsert_on(connection, owner, entries, now)
            .await?;
        Ok(Captured {
            stored: entries.len(),
            skipped: admitted.skipped + admitted.unpublished,
            unpublished: admitted.unpublished,
            swept: housekept.swept,
        })
    }

    /// One operator page of `fleet`'s memory, holding the workspace's shared
    /// entries too when the fleet may read them.
    ///
    /// # Errors
    /// Refuses a fleet `workspace` does not hold, and reports a store that
    /// would not answer.
    pub async fn page(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        view: View<'_>,
        after: Option<After<'_>>,
        limit: i64,
    ) -> Result<Vec<Record>> {
        let access = self.access_in(workspace, fleet).await?;
        let owner = Owner { workspace, fleet };
        self.store()
            .page(owner, access.grants.read, view, after, limit)
            .await
    }

    /// Removes one of `fleet`'s own entries; another fleet's entry under the
    /// same key is never touched.
    ///
    /// # Errors
    /// Refuses a fleet `workspace` does not hold and a key the fleet is not
    /// holding, and reports a store that would not answer.
    pub async fn forget(&self, workspace: &Uuid7, fleet: &Uuid7, key: &str) -> Result<()> {
        self.access_in(workspace, fleet).await?;
        let owner = Owner { workspace, fleet };
        self.store()
            .forget(owner, key)
            .await?
            .then_some(())
            .ok_or_else(entry_not_found)
    }

    /// Sets `fleet`'s shared-memory grants, answering both as they now stand.
    ///
    /// # Errors
    /// Refuses a fleet `workspace` does not hold, and reports a database that
    /// would not answer.
    pub async fn set_access(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        change: MemoryAccessRequest,
    ) -> Result<MemoryAccess> {
        let access = self
            .directory()
            .set(workspace, fleet, change, self.activity_streams.as_ref())
            .await?
            .ok_or_else(fleet_not_found)?;
        if change.read.is_none() && change.publish.is_none() {
            return Ok(access);
        }
        let (workspace_id, fleet_id) = (workspace.as_str(), fleet.as_str());
        let MemoryAccess { read, publish } = access;
        let event = EVENT_ACCESS_CHANGED;
        let message = "a fleet's shared-memory grants changed";
        tracing::debug!(message, workspace_id, fleet_id, read, publish, event);
        Ok(access)
    }
}
