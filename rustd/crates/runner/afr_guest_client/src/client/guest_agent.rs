//! [`GuestAgent`] implementation over [`Client`].

use std::borrow::Cow;
use std::io;

use af_core::clock::saturating_millis;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{
    CountParams, Counted, HostsParams, ImportEntryKind, KillParams, Leaf, LeafParams, METHOD_COUNT,
    METHOD_DELETE_FILE, METHOD_FREEZE, METHOD_HOSTS, METHOD_KILL, METHOD_LIST_DIR,
    METHOD_LIST_PROCESSES, METHOD_PROCESS_STATUS, METHOD_QUIESCE_RELEASE, METHOD_READ_FILE,
    METHOD_RECOVERY_IDLE, METHOD_RENEW, METHOD_SEARCH, METHOD_SPAWN, METHOD_THAW, METHOD_WRITE,
    METHOD_WRITE_FILE, PathParams, ProcessListParams, ProcessListResult, ProcessStatusParams,
    ProcessStatusResult, QuiesceReleaseParams, QuiesceWalked, ReadParams, ReadResult,
    RecoveryParams, RecoveryProof, RenewParams, RenewedWorkspace, SpawnParams, WriteFileParams,
    WriteParams,
};
use af_guest_wire::{AgentStream, FileContent, Found, Imported, Listing, Search, Sizes};
use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncWrite};

use super::Client;
use super::call::Reply;
use crate::api::{GuestAgent, Process, ProcessId, Spawn};

#[async_trait::async_trait]
impl GuestAgent for Client {
    fn sizes(&self) -> Sizes {
        self.sizes
    }

    async fn recovery_idle(&self) -> Result<bool> {
        self.fetch(
            METHOD_RECOVERY_IDLE,
            &RecoveryParams {
                proof: RecoveryProof::FileJobs,
            },
        )
        .await
    }

    async fn calls_idle(&self) -> Result<bool> {
        let params = RecoveryParams {
            proof: RecoveryProof::Calls,
        };
        self.fetch(METHOD_RECOVERY_IDLE, &params).await
    }

    async fn freeze_tenant(&self) -> Result<()> {
        self.order(METHOD_FREEZE, &LeafParams { leaf: Leaf::Tenant })
            .await
    }

    async fn thaw_tenant(&self) -> Result<()> {
        self.order(METHOD_THAW, &LeafParams { leaf: Leaf::Tenant })
            .await
    }

    async fn pids_refused(&self) -> Result<u64> {
        self.fetch(
            METHOD_COUNT,
            &CountParams {
                count: Counted::PidsRefused,
            },
        )
        .await
    }

    async fn spawn(&self, spawn: &Spawn) -> Result<Process> {
        self.mark_used();
        let params = SpawnParams {
            argv: Cow::Borrowed(spawn.argv()),
            cwd: spawn.working_directory().map(Cow::Borrowed),
            env: Cow::Borrowed(spawn.environment()),
            pty: spawn.on_terminal(),
            daemon: spawn.is_daemon(),
            timeout_ms: spawn.time_limit().map(saturating_millis),
        };
        self.ask(self.deadline, METHOD_SPAWN, &params, Reply::Process)
            .await
    }

    async fn write(&self, process: ProcessId, data: Bytes) -> Result<()> {
        self.order(
            METHOD_WRITE,
            &WriteParams {
                process_id: process.get(),
                data,
            },
        )
        .await
    }

    async fn kill(&self, process: ProcessId) -> Result<()> {
        self.order(
            METHOD_KILL,
            &KillParams {
                process_id: process.get(),
            },
        )
        .await
    }

    async fn list_processes(&self) -> Result<ProcessListResult> {
        self.fetch(METHOD_LIST_PROCESSES, &ProcessListParams).await
    }

    async fn process_status(&self, process: ProcessId) -> Result<ProcessStatusResult> {
        self.fetch(
            METHOD_PROCESS_STATUS,
            &ProcessStatusParams {
                process_id: process.get(),
            },
        )
        .await
    }

    async fn hosts(&self, file: &str) -> Result<()> {
        self.order(
            METHOD_HOSTS,
            &HostsParams {
                file: Cow::Borrowed(file),
            },
        )
        .await
    }

    async fn dial_port(&self, port: u32) -> io::Result<Box<dyn AgentStream>> {
        let route = self.route.as_ref().ok_or(io::ErrorKind::Unsupported)?;
        route.dial_port(port).await
    }

    async fn read_file(&self, path: &str, max_bytes: u64) -> Result<FileContent> {
        let params = ReadParams {
            path: Cow::Borrowed(path),
            max_bytes,
        };
        let read: ReadResult = self.fetch(METHOD_READ_FILE, &params).await?;
        Ok(FileContent {
            data: read.content,
            truncated: read.truncated,
        })
    }

    async fn read_artifact(&self, path: &str, max_bytes: u64) -> Result<FileContent> {
        let params = ReadParams {
            path: Cow::Borrowed(path),
            max_bytes,
        };
        let read: ReadResult = self
            .fetch(af_guest_wire::protocol::METHOD_READ_ARTIFACT, &params)
            .await?;
        Ok(FileContent {
            data: read.content,
            truncated: read.truncated,
        })
    }

    async fn write_file(&self, path: &str, data: Bytes) -> Result<()> {
        self.mark_used();
        self.order(
            METHOD_WRITE_FILE,
            &WriteFileParams {
                path: Cow::Borrowed(path),
                content: data,
            },
        )
        .await
    }

    async fn delete_file(&self, path: &str) -> Result<()> {
        self.mark_used();
        self.order(
            METHOD_DELETE_FILE,
            &PathParams {
                path: Cow::Borrowed(path),
            },
        )
        .await
    }

    async fn list_dir(&self, path: &str) -> Result<Listing> {
        self.fetch(
            METHOD_LIST_DIR,
            &PathParams {
                path: Cow::Borrowed(path),
            },
        )
        .await
    }

    async fn search(&self, search: &Search) -> Result<Found> {
        self.fetch(METHOD_SEARCH, search).await
    }

    async fn import(
        &self,
        at: &str,
        tree: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<Imported> {
        self.mark_used();
        self.import_tree(at, tree).await
    }

    async fn import_stream_open(&self, at: &str, clean_target: bool) -> Result<u64> {
        self.mark_used();
        Self::import_stream_open(self, at, clean_target).await
    }

    async fn import_stream_entry(
        &self,
        transfer_id: u64,
        path: &str,
        mode: u32,
        entry: ImportEntryKind<'_>,
    ) -> Result<()> {
        Self::import_stream_entry(self, transfer_id, path, mode, entry).await
    }

    async fn import_stream_chunk(&self, transfer_id: u64, data: Bytes) -> Result<()> {
        Self::import_stream_chunk(self, transfer_id, data).await
    }

    async fn import_stream_hole(&self, transfer_id: u64, bytes: u64) -> Result<()> {
        Self::import_stream_hole(self, transfer_id, bytes).await
    }

    async fn import_stream_commit(&self, transfer_id: u64) -> Result<Imported> {
        Self::import_stream_commit(self, transfer_id).await
    }

    async fn import_stream_abort(&self, transfer_id: u64) -> Result<()> {
        Self::import_stream_abort(self, transfer_id).await
    }

    async fn export(
        &self,
        paths: &[&str],
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<()> {
        self.export_tree(paths, into).await
    }

    async fn quiesce_walk(
        &self,
        parent: Option<&str>,
        into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<QuiesceWalked> {
        self.walk_quiesce(parent, into).await
    }

    async fn quiesce_release(&self, quiesce: u64, generation: Option<&str>) -> Result<()> {
        self.order(
            METHOD_QUIESCE_RELEASE,
            &QuiesceReleaseParams {
                quiesce,
                generation: generation.map(str::to_owned),
            },
        )
        .await
    }

    async fn renew(&self) -> Result<()> {
        self.order(
            METHOD_RENEW,
            &RenewParams {
                workspace: RenewedWorkspace::Emptied,
            },
        )
        .await
    }
}
