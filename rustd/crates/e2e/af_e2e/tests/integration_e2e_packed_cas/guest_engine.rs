//! Cross-platform empty-workspace sandbox engine backed by real
//! `afg_agent::Server` and `afr_guest_client::Client` over anonymous Unix
//! stream pairs, exposing `Root::Toolbox` custody for format v2 packed
//! checkpoint capture and zero-spool `fs/import_stream` restore.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use af_core::id::Uuid7;
use af_guest_wire::{Sizes, protocol::ProcessState};
use af_wire::runner::{Isolation, SandboxEngine};
use afr_engine::{
    Capabilities, EgressPlan, Engine, Environment, Granted, Killed, Limits, ParkMode, Parked,
    Quiescence, ResourceFacts, Root, Sandbox, SandboxSpec, SandboxState, Snapshots, Sweep, Swept,
};
use afr_guest_client::{Client, GuestAgent, ProcessId};
use tempfile::TempDir;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

const TOOLBOX_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const GUEST_AGENT_DIGEST: &str = "2222222222222222222222222222222222222222222222222222222222222222";

#[derive(Debug, Clone)]
pub(super) struct EmptyGuestEngine {
    pub(super) prepared_count: Arc<AtomicUsize>,
}

impl EmptyGuestEngine {
    pub(super) fn new() -> Self {
        Self {
            prepared_count: Arc::new(AtomicUsize::new(0)),
        }
    }
}

fn connect_guest(root: &Path) -> afr_engine::Result<(Client, JoinHandle<()>)> {
    let (host_std, guest_std) = std::os::unix::net::UnixStream::pair().map_err(io_err)?;
    guest_std.set_nonblocking(true).map_err(io_err)?;
    let guest_stream = tokio::net::UnixStream::from_std(guest_std).map_err(io_err)?;
    let root_owned = root.to_path_buf();
    let server = tokio::spawn(async move {
        let _served = afg_agent::streamed(guest_stream).serve(&root_owned).await;
    });
    let client = Client::connected(host_std, Sizes::DEFAULT).map_err(|err| client_err(&err))?;
    Ok((client, server))
}

fn io_err(err: io::Error) -> afr_engine::Error {
    err.into()
}

fn client_err(err: &af_guest_wire::error::Error) -> afr_engine::Error {
    io::Error::other(err.to_string()).into()
}

#[async_trait::async_trait]
impl Engine for EmptyGuestEngine {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            engine: SandboxEngine::Firecracker,
            isolation: Isolation::HardwareVm,
            parks: &[],
            snapshots: false,
            resources: ResourceFacts::ENFORCED,
        }
    }

    fn grant(&self, limits: Limits) -> afr_engine::Result<Granted> {
        self.capabilities().grant(limits)
    }

    fn admission_bound(&self) -> Option<afr_engine::AdmissionBound> {
        None
    }

    async fn prepare(&self, spec: SandboxSpec<'_>) -> afr_engine::Result<Box<dyn Sandbox>> {
        let workspace = tempfile::tempdir().map_err(io_err)?;
        let (client, server) = connect_guest(workspace.path())?;
        self.prepared_count.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(EmptyGuestSandbox {
            id: spec.id.clone(),
            environment: Environment {
                engine: SandboxEngine::Firecracker,
                root: Root::Toolbox {
                    digest: TOOLBOX_DIGEST.into(),
                },
                guest_agent: Some(GUEST_AGENT_DIGEST.into()),
            },
            granted: spec.granted,
            client,
            server: Mutex::new(Some(server)),
            workspace,
            ended: AtomicBool::new(false),
        }))
    }

    async fn sweep(&self, _scope: Sweep<'_>) -> afr_engine::Result<Swept> {
        Ok(Swept::default())
    }
}

#[derive(Debug)]
struct EmptyGuestSandbox {
    id: Uuid7,
    environment: Environment,
    granted: Granted,
    client: Client,
    server: Mutex<Option<JoinHandle<()>>>,
    workspace: TempDir,
    ended: AtomicBool,
}

#[async_trait::async_trait]
impl Sandbox for EmptyGuestSandbox {
    fn id(&self) -> &Uuid7 {
        &self.id
    }

    fn environment(&self) -> &Environment {
        &self.environment
    }

    fn granted(&self) -> &Granted {
        &self.granted
    }

    fn agent(&self) -> &dyn GuestAgent {
        &self.client
    }

    fn state(&self) -> SandboxState {
        if self.ended.load(Ordering::SeqCst) {
            SandboxState::Ended
        } else {
            SandboxState::Running
        }
    }

    async fn quiesce(&self) -> afr_engine::Result<Quiescence> {
        match self.client.list_processes().await {
            Ok(list)
                if list.processes.iter().all(|proc_item| {
                    proc_item.daemon || proc_item.status != ProcessState::Running
                }) =>
            {
                Ok(Quiescence::Quiet)
            }
            _ => Ok(Quiescence::Busy),
        }
    }

    async fn park(self: Box<Self>, _mode: ParkMode) -> afr_engine::Result<Box<dyn Parked>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "parking disabled in E2E fixture",
        )
        .into())
    }

    async fn egress(&mut self, _plan: EgressPlan<'_>) -> afr_engine::Result<()> {
        Ok(())
    }

    fn snapshots(&self) -> Option<&dyn Snapshots> {
        None
    }

    async fn kill(&self) -> Killed {
        self.ended.store(true, Ordering::SeqCst);
        if let Ok(list) = self.client.list_processes().await {
            for proc_item in list.processes {
                let _killed = self.client.kill(ProcessId::new(proc_item.process_id)).await;
            }
        }
        Killed::Settled
    }

    async fn destroy(self: Box<Self>) -> afr_engine::Result<()> {
        let this = *self;
        let Self {
            client,
            server,
            workspace,
            ..
        } = this;
        drop(client);
        if let Some(handle) = server.into_inner() {
            let _joined = handle.await;
        }
        drop(workspace);
        Ok(())
    }
}
