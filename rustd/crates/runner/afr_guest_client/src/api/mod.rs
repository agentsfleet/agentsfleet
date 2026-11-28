//! What the supervisor asks of a sandbox, as the trait the agent loop calls.

use std::fmt;

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncWrite};

use af_guest_wire::error::{Result, file_calls_unsupported, no_inner_environment, no_tenant_leaf};
use af_guest_wire::protocol::QuiesceWalked;
use af_guest_wire::{FileContent, Found, Imported, Listing, Search, Sizes};

mod process;

pub use self::process::{Process, ProcessEvent, ProcessId, Spawn};

/// Processes and files inside one sandbox.
///
/// Every path is inside `/workspace`; one that escapes it, through `..` or a
/// symbolic link, is refused.
#[async_trait::async_trait]
pub trait GuestAgent: Send + Sync + fmt::Debug {
    /// Proves every previously accepted file operation has finished.
    ///
    /// # Errors
    /// Unsupported or unreachable guest agents cannot authorize a checkpoint.
    async fn recovery_idle(&self) -> Result<bool> {
        Err(file_calls_unsupported())
    }

    /// Whether no call it accepted still runs; a tenant process left behind
    /// is not counted, since the quiesce pause freezes it.
    ///
    /// # Errors
    /// As [`GuestAgent::recovery_idle`].
    async fn calls_idle(&self) -> Result<bool> {
        Err(file_calls_unsupported())
    }

    /// Stops every tenant process where it stands, the guest agent answering
    /// on; one with no tenant leaf refuses, as
    /// [`Error::is_no_tenant_leaf`](af_guest_wire::Error::is_no_tenant_leaf) reads.
    ///
    /// # Errors
    /// It has no leaf, or the leaf did not freeze and was thawed again.
    async fn freeze_tenant(&self) -> Result<()> {
        Err(no_tenant_leaf())
    }

    /// Lets every tenant process run on.
    ///
    /// # Errors
    /// It has no leaf, or the leaf did not thaw.
    async fn thaw_tenant(&self) -> Result<()> {
        Err(no_tenant_leaf())
    }

    /// The forks its sandbox's process cap has refused since the sandbox
    /// started. One that caps no process refuses none.
    ///
    /// # Errors
    /// The guest agent is unreachable, or its count could not be read.
    async fn pids_refused(&self) -> Result<u64> {
        Ok(0)
    }

    /// What this guest agent's link holds to: its read size, the output its
    /// events keep at each edge and its frame. A stand-in keeps the
    /// defaults.
    fn sizes(&self) -> Sizes {
        Sizes::DEFAULT
    }

    /// Starts a process and returns the channel its events arrive on.
    async fn spawn(&self, spawn: &Spawn) -> Result<Process>;

    /// Queues bytes for a running process's input.
    ///
    /// Answered once the bytes are queued, not once the process has read
    /// them, so a process that never reads cannot stall its caller; a write
    /// past the queue's bound is refused instead.
    async fn write(&self, process: ProcessId, data: Bytes) -> Result<()>;

    /// Ends a process and every descendant in its group.
    async fn kill(&self, process: ProcessId) -> Result<()>;

    // The file calls default to one refusal. Only the client serves them for
    // real; a stand-in guest agent overrides the ones its suite reaches and
    // inherits the refusal for the rest, rather than stubbing each.

    /// Reads a regular file, at most `max_bytes` of it.
    async fn read_file(&self, _path: &str, _max_bytes: u64) -> Result<FileContent> {
        Err(file_calls_unsupported())
    }

    /// Writes a regular file, replacing what was there.
    async fn write_file(&self, _path: &str, _data: Bytes) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Removes a regular file; a link, a directory or a device is refused.
    async fn delete_file(&self, _path: &str) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Lists a directory, up to the most one answer carries.
    async fn list_dir(&self, _path: &str) -> Result<Listing> {
        Err(file_calls_unsupported())
    }

    /// Walks below `search.path` once, on the sandbox's own disk, skipping
    /// `.git` and what `.gitignore` names and following no link, and answers
    /// its files, or the lines in them that hold its pattern, in path order,
    /// cut to one frame.
    async fn search(&self, _search: &Search) -> Result<Found> {
        Err(file_calls_unsupported())
    }

    /// Unpacks the tar stream `tree` under `at`, made when absent, each entry
    /// owned by the guest agent's user with its mode kept. One entry leaving the
    /// workspace, by its name or a link's target, refuses the whole import
    /// before anything is written.
    async fn import(
        &self,
        _at: &str,
        _tree: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<Imported> {
        Err(file_calls_unsupported())
    }

    /// Writes `paths`, and everything below each, into `into` as a tar
    /// stream; a link is packed as a link, never followed.
    async fn export(
        &self,
        _paths: &[&str],
        _into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Walks the workspace under a save's pause and writes into `into`, as a
    /// tar stream, every entry whose identity changed since the quiesce that
    /// published `parent`; the whole workspace when it holds no identities
    /// for `parent`. The answer says which, and what is gone.
    ///
    /// # Errors
    /// The walk or the stream failed; the guest agent keeps no quiesce.
    async fn quiesce_walk(
        &self,
        _parent: Option<&str>,
        _into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<QuiesceWalked> {
        Err(file_calls_unsupported())
    }

    /// Ends `quiesce`. With `generation`, the daemon committed it, and its
    /// identities are what the next walk against `generation` reads against.
    ///
    /// # Errors
    /// The guest agent holds no such quiesce.
    async fn quiesce_release(&self, _quiesce: u64, _generation: Option<&str>) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Ends every process the sandbox's inner environment runs, empties the
    /// workspace and builds the environment again, without restarting the
    /// sandbox: a restore then imports its tree into the fresh workspace.
    /// Answers once no process of the old environment remains.
    ///
    /// # Errors
    /// The guest agent builds no inner environment, or it could not be torn
    /// down or built again.
    async fn renew(&self) -> Result<()> {
        Err(no_inner_environment())
    }

    /// Writes every change made to the workspace back to its disk, which
    /// holds them all once this answers: what a save of the disk's blocks
    /// waits for, with tenant code held still.
    ///
    /// # Errors
    /// The guest agent serves no files, or the file system would not write
    /// back.
    async fn flush(&self) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Ends every process the sandbox's inner environment runs and unmounts
    /// the workspace's disk, which the host may then put another generation
    /// in place of. Until [`GuestAgent::attach`], it starts no process and
    /// serves no file.
    ///
    /// # Errors
    /// The guest agent builds no inner environment or mounts no disk, a call
    /// still runs, or the disk would not unmount; the environment is then as
    /// it was.
    async fn detach(&self) -> Result<()> {
        Err(no_inner_environment())
    }

    /// Mounts the workspace's disk again and builds the inner environment
    /// over it; answers once the workspace serves.
    ///
    /// # Errors
    /// The guest agent builds no inner environment, or the disk would not
    /// mount.
    async fn attach(&self) -> Result<()> {
        Err(no_inner_environment())
    }
}

#[cfg(test)]
mod tests;
