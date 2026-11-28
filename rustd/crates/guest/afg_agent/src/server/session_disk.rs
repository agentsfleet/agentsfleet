//! The calls on the workspace's disk: flushed for a save of its blocks, and
//! detached and attached around a restore that puts another generation in
//! its place.
//!
//! ```text
//!   fs/flush    the workspace's changes written back to the disk
//!   env/detach  no call runs ─► the session's handle closed ─► every process
//!               inside ended ─► the disk unmounted          the host rewinds
//!   env/attach  the disk mounted ─► the environment built ─► the handle opened
//! ```
//!
//! The session holds the one handle a file call reaches the workspace
//! through. A disk unmounts only once nothing holds a file on it, so the
//! handle is closed first, and until it is opened again every file call and
//! every spawn is refused.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use jsonrpsee_types::Id;

use super::{Session, reply};
use crate::server::files::Workspace;
use crate::server::launch::InnerEnvironment;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::DiskParams;

/// Why a file call or a spawn is refused between a detach and its attach.
const DETAIL_DETACHED: &str = "the workspace's disk is detached";
/// Why a detach is refused while a call still runs.
const DETAIL_BUSY: &str = "a call on the workspace still runs";

/// The session's hold on the workspace: its handle while the disk is
/// mounted, none while it is detached.
#[derive(Debug, Clone)]
pub(super) struct Mount {
    root: PathBuf,
    handle: Arc<Mutex<Option<Arc<Workspace>>>>,
}

impl Mount {
    /// The hold on `workspace`, mounted.
    pub(super) fn of(workspace: Arc<Workspace>) -> Self {
        Self {
            root: workspace.root().to_owned(),
            handle: Arc::new(Mutex::new(Some(workspace))),
        }
    }

    /// The workspace's handle; refused while its disk is detached.
    pub(super) fn held(&self) -> Result<Arc<Workspace>> {
        let handle = self.handle.lock().unwrap_or_else(PoisonError::into_inner);
        let held = handle.as_ref().map(Arc::clone);
        held.ok_or_else(|| error::inner_unavailable(io::Error::other(DETAIL_DETACHED)))
    }

    /// Closes the handle, so nothing of the session holds the disk.
    fn close(&self) {
        *self.handle.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Opens the handle on what is mounted at the workspace now.
    fn open(&self) -> Result<()> {
        let opened = Arc::new(Workspace::open(&self.root)?);
        *self.handle.lock().unwrap_or_else(PoisonError::into_inner) = Some(opened);
        Ok(())
    }
}

impl Session {
    /// Writes the workspace's changes back to its disk, on the blocking
    /// pool: it waits on the disk.
    pub(super) fn flush(&mut self, id: Id<'static>, params: Result<DiskParams>) {
        self.on_files(id, params, |workspace, _disk: DiskParams| workspace.flush());
    }

    /// Ends the inner environment and unmounts the workspace's disk. No
    /// transfer and no call of the session may hold a file on it, so both
    /// are let go first, and a call still running refuses the detach.
    pub(super) fn detach(&mut self, id: Id<'static>, params: Result<DiskParams>) {
        let inner = params.and_then(|_disk| self.unheld());
        match inner {
            Ok(inner) => self.on_disk(id, move |mount| {
                mount.close();
                inner.detach().inspect_err(|_stayed| {
                    // The disk stayed, and so does the handle on it.
                    let _reopened = mount.open();
                })
            }),
            Err(failure) => self.answer::<()>(id, Err(failure)),
        }
    }

    /// Mounts the workspace's disk, builds the inner environment over it and
    /// opens the session's handle on it again.
    pub(super) fn attach(&mut self, id: Id<'static>, params: Result<DiskParams>) {
        let inner =
            params.and_then(|_disk| self.inner.clone().ok_or_else(error::no_inner_environment));
        match inner {
            Ok(inner) => self.on_disk(id, move |mount| {
                inner.attach()?;
                mount.open().map_err(io::Error::other)
            }),
            Err(failure) => self.answer::<()>(id, Err(failure)),
        }
    }

    /// The inner environment, once nothing of the session holds the disk:
    /// every transfer dropped, every finished call reaped, none running, and
    /// what a save tracked forgotten with the environment it tracked.
    fn unheld(&mut self) -> Result<Arc<dyn InnerEnvironment>> {
        let inner = self.inner.clone().ok_or_else(error::no_inner_environment)?;
        while let Some(served) = self.calls.try_join_next() {
            self.reaped(served);
        }
        if !self.calls.is_empty() {
            return Err(error::inner_unavailable(io::Error::new(
                io::ErrorKind::ResourceBusy,
                DETAIL_BUSY,
            )));
        }
        self.transfers.clear();
        self.quiesces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .renewed();
        Ok(inner)
    }

    /// Runs `call` on the session's hold of the workspace, on the blocking
    /// pool and holding no handle of its own: the teardown it waits for
    /// reaps every process inside, which the runtime's own thread does.
    fn on_disk(
        &mut self,
        id: Id<'static>,
        call: impl FnOnce(&Mount) -> io::Result<()> + Send + 'static,
    ) {
        let mount = self.workspace.clone();
        self.calls.spawn_blocking(move || {
            let done = call(&mount).map_err(error::inner_unavailable);
            (reply(id, done), None)
        });
    }
}
