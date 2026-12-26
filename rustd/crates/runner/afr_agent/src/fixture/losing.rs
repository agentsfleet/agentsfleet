//! A guest agent that loses one call and serves every other.

use af_guest_wire::{FileContent, Listing, Result};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use tokio::io::AsyncWrite;

/// The call whose answer never comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    Listing,
    Kill,
}

/// `agent`, but its link is gone whenever `lost` is asked.
#[derive(Debug)]
pub(crate) struct Losing<'a> {
    pub(crate) agent: &'a dyn GuestAgent,
    pub(crate) lost: Lost,
}

impl Losing<'_> {
    fn ask(&self, call: Lost) -> Result<()> {
        if self.lost == call {
            return Err(af_guest_wire::error::connection_lost());
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl GuestAgent for Losing<'_> {
    async fn spawn(&self, spawn: &Spawn) -> Result<Process> {
        self.agent.spawn(spawn).await
    }
    async fn write(&self, process: ProcessId, data: Bytes) -> Result<()> {
        self.agent.write(process, data).await
    }
    async fn kill(&self, process: ProcessId) -> Result<()> {
        self.ask(Lost::Kill)?;
        self.agent.kill(process).await
    }
    async fn read_file(&self, path: &str, max_bytes: u64) -> Result<FileContent> {
        self.agent.read_file(path, max_bytes).await
    }
    async fn write_file(&self, path: &str, data: Bytes) -> Result<()> {
        self.agent.write_file(path, data).await
    }
    async fn list_dir(&self, path: &str) -> Result<Listing> {
        self.ask(Lost::Listing)?;
        self.agent.list_dir(path).await
    }
    async fn export(
        &self,
        paths: &[&str],
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<()> {
        self.agent.export(paths, into).await
    }
}
