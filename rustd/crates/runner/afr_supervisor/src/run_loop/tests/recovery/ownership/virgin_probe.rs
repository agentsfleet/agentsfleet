//! Minimal sandbox fixture that records `env/renew` calls against virgin vs reused state.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

use af_chunk_store::{ChunkSource, MemoryStore};
use af_core::id::Uuid7;
use af_guest_wire::protocol::ImportEntryKind;
use af_guest_wire::tree::StreamUnpacker;
use afr_engine::{
    EgressPlan, Environment, FileSnapshots, Granted, Killed, ParkMode, Parked, Quiesced,
    Quiescence, Sandbox, SandboxState, SnapshotRef, Snapshots, fresh_sandbox_id,
};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use cap_std::{ambient_authority, fs::Dir};

#[derive(Debug)]
pub(super) struct VirginProbe {
    id: Uuid7,
    env: Environment,
    granted: Granted,
    virgin: AtomicBool,
    pub(super) renewed: AtomicUsize,
    workspace: PathBuf,
    snapshots: FileSnapshots,
    pub(super) store: Arc<MemoryStore>,
    streams: Mutex<BTreeMap<u64, StreamUnpacker>>,
    next_stream: AtomicU64,
}

impl VirginProbe {
    pub(super) fn new(
        workspace: PathBuf,
        env: Environment,
        granted: Granted,
        virgin: bool,
        spools: PathBuf,
        store: Arc<MemoryStore>,
    ) -> Self {
        let chunk_store = Arc::clone(&store) as Arc<dyn af_chunk_store::ChunkStore>;
        Self {
            id: fresh_sandbox_id(),
            env,
            granted,
            virgin: AtomicBool::new(virgin),
            renewed: AtomicUsize::new(0),
            workspace,
            snapshots: FileSnapshots::new(Some(chunk_store), spools),
            store,
            streams: Mutex::default(),
            next_stream: AtomicU64::new(0),
        }
    }
}

#[async_trait::async_trait]
impl GuestAgent for VirginProbe {
    async fn spawn(&self, _: &Spawn) -> af_guest_wire::Result<Process> {
        self.virgin.store(false, Ordering::Release);
        Err(std::io::Error::other("unused").into())
    }
    async fn write(&self, _: ProcessId, _: Bytes) -> af_guest_wire::Result<()> {
        Ok(())
    }
    async fn kill(&self, _: ProcessId) -> af_guest_wire::Result<()> {
        Ok(())
    }
    async fn renew(&self) -> af_guest_wire::Result<()> {
        self.renewed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn import_stream_open(&self, at: &str, clean_target: bool) -> af_guest_wire::Result<u64> {
        self.virgin.store(false, Ordering::Release);
        let dir = Dir::open_ambient_dir(&self.workspace, ambient_authority())?;
        let unpacker = StreamUnpacker::open(dir, PathBuf::from(at), clean_target, Arc::default())?;
        let id = self.next_stream.fetch_add(1, Ordering::SeqCst);
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, unpacker);
        Ok(id)
    }
    async fn import_stream_entry(
        &self,
        transfer_id: u64,
        path: &str,
        mode: u32,
        entry: ImportEntryKind<'_>,
    ) -> af_guest_wire::Result<()> {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&transfer_id)
            .ok_or_else(|| af_guest_wire::error::invalid_params("missing stream"))?
            .entry(path, mode, entry)
    }
    async fn import_stream_chunk(
        &self,
        transfer_id: u64,
        data: Bytes,
    ) -> af_guest_wire::Result<()> {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&transfer_id)
            .ok_or_else(|| af_guest_wire::error::invalid_params("missing stream"))?
            .chunk(&data)
    }
    async fn import_stream_hole(&self, transfer_id: u64, bytes: u64) -> af_guest_wire::Result<()> {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&transfer_id)
            .ok_or_else(|| af_guest_wire::error::invalid_params("missing stream"))?
            .hole(bytes)
    }
    async fn import_stream_commit(
        &self,
        transfer_id: u64,
    ) -> af_guest_wire::Result<af_guest_wire::Imported> {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&transfer_id)
            .ok_or_else(|| af_guest_wire::error::invalid_params("missing stream"))?
            .commit()
    }
    async fn import_stream_abort(&self, transfer_id: u64) -> af_guest_wire::Result<()> {
        let removed = self
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&transfer_id);
        if let Some(unpacker) = removed {
            unpacker.abort();
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Sandbox for VirginProbe {
    fn id(&self) -> &Uuid7 {
        &self.id
    }
    fn environment(&self) -> &Environment {
        &self.env
    }
    fn granted(&self) -> &Granted {
        &self.granted
    }
    fn agent(&self) -> &dyn GuestAgent {
        self
    }
    fn is_virgin(&self) -> bool {
        self.virgin.load(Ordering::Acquire)
    }
    fn state(&self) -> SandboxState {
        SandboxState::Running
    }
    async fn quiesce(&self) -> afr_engine::Result<Quiescence> {
        Ok(Quiescence::Quiet)
    }
    async fn park(self: Box<Self>, _: ParkMode) -> afr_engine::Result<Box<dyn Parked>> {
        Err(std::io::Error::other("unused").into())
    }
    async fn egress(&mut self, _: EgressPlan<'_>) -> afr_engine::Result<()> {
        Ok(())
    }
    fn snapshots(&self) -> Option<&dyn Snapshots> {
        Some(self)
    }
    async fn kill(&self) -> Killed {
        Killed::Settled
    }
    async fn destroy(self: Box<Self>) -> afr_engine::Result<()> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl Snapshots for VirginProbe {
    async fn quiesce(&self, parent: Option<&Uuid7>) -> afr_engine::Result<Box<dyn Quiesced + '_>> {
        self.snapshots.quiesce(self, parent).await
    }
    async fn publish<'a>(
        &'a self,
        quiesced: Box<dyn Quiesced + 'a>,
        id: Uuid7,
    ) -> afr_engine::Result<SnapshotRef> {
        self.snapshots.publish(self, quiesced, id).await
    }
    async fn take(&self, id: Uuid7) -> afr_engine::Result<SnapshotRef> {
        self.snapshots.take(self, id).await
    }
    async fn restore(&self, snapshot: &SnapshotRef) -> afr_engine::Result<()> {
        self.snapshots.restore(self, snapshot).await
    }
    async fn restore_from(
        &self,
        snapshot: &SnapshotRef,
        source: &dyn ChunkSource,
    ) -> afr_engine::Result<()> {
        self.snapshots.restore_from(self, snapshot, source).await
    }
    async fn forget(&self, snapshot: &SnapshotRef) -> afr_engine::Result<()> {
        self.snapshots.forget(snapshot).await
    }
}
