//! A scripted guest with a `DevTools` byte route and a recorded hosts file.

use std::io;

use af_guest_wire::AgentStream;
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use afr_tools::sandbox::ScriptedGuest;
use bytes::Bytes;
use parking_lot::Mutex;
use tokio::io::DuplexStream;

#[derive(Debug, Default)]
pub(super) struct BrowserGuest {
    pub(super) processes: ScriptedGuest,
    pub(super) route: Mutex<Option<(u16, DuplexStream)>>,
    pub(super) host_writes: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl GuestAgent for BrowserGuest {
    async fn spawn(&self, spawn: &Spawn) -> af_guest_wire::Result<Process> {
        self.processes.spawn(spawn).await
    }

    async fn write(&self, process: ProcessId, data: Bytes) -> af_guest_wire::Result<()> {
        self.processes.write(process, data).await
    }

    async fn kill(&self, process: ProcessId) -> af_guest_wire::Result<()> {
        self.processes.kill(process).await
    }

    async fn hosts(&self, file: &str) -> af_guest_wire::Result<()> {
        self.host_writes.lock().push(file.to_owned());
        Ok(())
    }

    async fn dial_loopback(&self, port: u16) -> io::Result<Box<dyn AgentStream>> {
        let (expected, stream) = self.route.lock().take().ok_or(io::ErrorKind::Unsupported)?;
        assert_eq!(port, expected);
        Ok(Box::new(stream))
    }
}
