//! Cross-platform in-process sandbox engine backed by real `afg_agent::Server`
//! and `afr_guest_client::Client` over anonymous Unix stream pairs.
//!
//! Seeds each sandbox with a fresh local Git repository and implements
//! `ParkMode::Stop` so parent workspaces persist across zero-token sleeps while
//! child subagent lanes execute in isolated directories and hand back real Git
//! diff overlays.

use std::io;
use std::path::Path;
use std::process::Command;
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

const MODULE_A_INIT: &str = "initial-a\n";
const MODULE_B_INIT: &str = "initial-b\n";

#[derive(Debug, Clone)]
pub(super) struct LocalGuestEngine {
    pub(super) active_sandboxes: Arc<AtomicUsize>,
}

impl LocalGuestEngine {
    pub(super) fn new() -> Self {
        Self {
            active_sandboxes: Arc::new(AtomicUsize::new(0)),
        }
    }
}

fn seed_git_workspace(root: &Path) -> io::Result<()> {
    std::fs::write(root.join("module_a.txt"), MODULE_A_INIT)?;
    std::fs::write(root.join("module_b.txt"), MODULE_B_INIT)?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "e2e@agentsfleet.test"][..],
        &["config", "user.name", "AgentsFleet E2E"][..],
        &["add", "-A"][..],
        &["commit", "-q", "-m", "initial"][..],
    ] {
        let status = Command::new("git").args(args).current_dir(root).status()?;
        if !status.success() {
            return Err(io::Error::other(format!("git {args:?} failed: {status}")));
        }
    }
    Ok(())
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
impl Engine for LocalGuestEngine {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            engine: SandboxEngine::Firecracker,
            isolation: Isolation::HardwareVm,
            parks: &[ParkMode::Stop],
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
        seed_git_workspace(workspace.path()).map_err(io_err)?;
        let (client, server) = connect_guest(workspace.path())?;
        self.active_sandboxes.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(LocalGuestSandbox {
            id: spec.id.clone(),
            environment: Environment {
                engine: SandboxEngine::Firecracker,
                root: Root::Host,
                guest_agent: None,
            },
            granted: spec.granted,
            client,
            server: Mutex::new(Some(server)),
            workspace,
            ended: AtomicBool::new(false),
            active_sandboxes: Arc::clone(&self.active_sandboxes),
        }))
    }

    async fn sweep(&self, _scope: Sweep<'_>) -> afr_engine::Result<Swept> {
        Ok(Swept::default())
    }
}

#[derive(Debug)]
struct LocalGuestSandbox {
    id: Uuid7,
    environment: Environment,
    granted: Granted,
    client: Client,
    server: Mutex<Option<JoinHandle<()>>>,
    workspace: TempDir,
    ended: AtomicBool,
    active_sandboxes: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Sandbox for LocalGuestSandbox {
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
                if list
                    .processes
                    .iter()
                    .all(|p| p.daemon || p.status != ProcessState::Running) =>
            {
                Ok(Quiescence::Quiet)
            }
            _ => Ok(Quiescence::Busy),
        }
    }
    async fn park(self: Box<Self>, mode: ParkMode) -> afr_engine::Result<Box<dyn Parked>> {
        let this = *self;
        let Self {
            id,
            environment,
            granted,
            client,
            server,
            workspace,
            active_sandboxes,
            ..
        } = this;
        drop(client);
        if let Some(handle) = server.into_inner() {
            let _joined = handle.await;
        }
        Ok(Box::new(LocalParkedSandbox {
            id,
            mode,
            environment,
            granted,
            workspace,
            active_sandboxes,
        }))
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
            active_sandboxes,
            ..
        } = this;
        drop(client);
        if let Some(handle) = server.into_inner() {
            let _joined = handle.await;
        }
        drop(workspace);
        active_sandboxes.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Debug)]
struct LocalParkedSandbox {
    id: Uuid7,
    mode: ParkMode,
    environment: Environment,
    granted: Granted,
    workspace: TempDir,
    active_sandboxes: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Parked for LocalParkedSandbox {
    fn id(&self) -> &Uuid7 {
        &self.id
    }
    fn mode(&self) -> ParkMode {
        self.mode
    }
    async fn resume(self: Box<Self>) -> afr_engine::Result<Box<dyn Sandbox>> {
        let this = *self;
        let (client, server) = connect_guest(this.workspace.path())?;
        Ok(Box::new(LocalGuestSandbox {
            id: this.id,
            environment: this.environment,
            granted: this.granted,
            client,
            server: Mutex::new(Some(server)),
            workspace: this.workspace,
            ended: AtomicBool::new(false),
            active_sandboxes: this.active_sandboxes,
        }))
    }
    async fn destroy(self: Box<Self>) -> afr_engine::Result<()> {
        let this = *self;
        drop(this.workspace);
        this.active_sandboxes.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}
