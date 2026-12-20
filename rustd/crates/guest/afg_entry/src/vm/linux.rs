//! The guest entry as the guest kernel's `init`: mount, then serve.
//!
//! ```text
//!   init (root) ─► /proc /sys /sys/fs/cgroup /dev /dev/pts /dev/shm
//!               ─► /run, a tmpfs only root writes
//!               ─► memory always overcommitted; loopback up
//!               ─► vda erofs at /toolbox; its /usr and /etc bound in place
//!               ─► vdb ext4 at /disk; its workspace/ and tmp/ at /workspace, /tmp
//!               ─► vdc, when attached: /etc/hosts and /etc/resolv.conf
//!               ─► every mount shared, so a hosts file swapped in later
//!                  reaches the inner environment, downstream of this namespace
//!               ─► fork ─► guest agent: root, never the out-of-memory killer's
//!                          pick, its files as the sandbox user, on vsock
//!                          ├─► what is touched on vdb recorded from here on,
//!                          │   so a save reads only that
//!                          ├─► the tenant leaf, its memory counted, its
//!                          │   processes capped and frozen for a quiesce,
//!                          │   opened as root
//!                          └─► the inner environment every tenant process runs in,
//!                              each placed in the tenant leaf
//!               ─► reaps until the guest agent ends, then powers the guest off
//! ```

use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use af_cgroup::{CGROUP_PROCS, CGROUP_ROOT};
use af_core::error_code::Coded as _;
use af_guest_wire::{AGENT_PORT, GUEST_USER, GuestEntry, WORKSPACE_ROOT};
use afg_agent::InnerEnvironment;
use rustix::mount::{MountPropagationFlags, mount_change};
use tokio_vsock::{VMADDR_CID_ANY, VsockAddr, VsockListener};

#[path = "mounts.rs"]
mod mounts_impl;

use self::mounts_impl::{DISK, DISK_WORKSPACE, HOSTS, RUN, mount_all};
#[cfg(test)]
use self::mounts_impl::{Mount, bind_names, mounts};
use super::cgroup::{leaf, tenant};
use super::tracker::tracker;
use super::{host_connection, loopback};
use crate::confine::Namespaced;
use crate::error::Result;

/// Where the guest kernel's overcommit policy is set.
const OVERCOMMIT_MEMORY: &str = "/proc/sys/vm/overcommit_memory";
/// The policy that never refuses an allocation so tenant OOMs are counted.
const ALWAYS: &str = "1";
/// Backoff after a transient `accept()` resource error (`EMFILE`/`ENFILE`).
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

/// Mounts the guest's file systems, starts the guest agent in a process of its
/// own and reaps every orphan until it ends, then powers the guest off.
///
/// # Errors
/// A file system would not mount or the guest agent could not start; the kernel
/// then ends the guest, since its `init` returned.
pub(crate) fn serve_vm(entry: GuestEntry) -> Result<()> {
    mount_all(entry)?;
    fs::write(OVERCOMMIT_MEMORY, ALWAYS)?;
    // A guest with no network device still serves its own processes on
    // `127.0.0.1`, as a package index or a test server does.
    loopback::raise()?;
    // Shared, so a hosts file the guest agent swaps in later reaches the inner
    // environment's namespace, downstream of this one.
    mount_change(
        "/",
        MountPropagationFlags::REC | MountPropagationFlags::SHARED,
    )
    .map_err(io::Error::from)?;
    // SAFETY: called from `init` before any thread exists, so the child is a
    // whole copy of this one process and may run anything.
    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(io::Error::last_os_error().into());
    }
    if child == 0 {
        let status = match agent(entry) {
            Ok(()) => 0,
            Err(failure) => {
                let error_code = failure.code().as_str();
                let reason = failure.told();
                tracing::error!(
                    event = "guest_failed",
                    error_code,
                    reason,
                    "the guest agent stopped"
                );
                let _flushed = io::stderr().flush();
                1
            }
        };
        // SAFETY: `_exit` ends the child at once, as a forked process must.
        unsafe { libc::_exit(status) };
    }
    reap_until(child);
    rustix::fs::sync();
    // SAFETY: `init` ending its guest is what this call is for; on success it
    // does not return.
    unsafe { libc::reboot(libc::RB_AUTOBOOT) };
    Err(io::Error::last_os_error().into())
}

/// Waits on every child until `agent` has ended, retrying `EINTR` and logging
/// non-zero exit or terminating signal of the guest agent.
fn reap_until(agent: libc::pid_t) {
    loop {
        let mut status = 0;
        // SAFETY: `status` is a live integer the call writes for its duration.
        let reaped = unsafe { libc::waitpid(-1, &raw mut status, 0) };
        if reaped == agent {
            if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) != 0 {
                let code = libc::WEXITSTATUS(status);
                tracing::error!(event = "guest_agent_exited", code);
            } else if libc::WIFSIGNALED(status) {
                let signal = libc::WTERMSIG(status);
                tracing::error!(event = "guest_agent_signaled", signal);
            }
            return;
        }
        if reaped < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return;
        }
    }
}

/// The guest agent: outside the inner environment it builds before any thread
/// exists, serving each host connection on vsock in turn, every process it
/// starts placed in the tenant leaf.
fn agent(entry: GuestEntry) -> Result<()> {
    if entry.pids_max == 0 || entry.max_frame_bytes == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "guest entry limits pids_max and max_frame_bytes must be non-zero",
        )
        .into());
    }
    let workspace = Path::new(WORKSPACE_ROOT);
    let leaf = leaf(Path::new(CGROUP_ROOT), entry.pids_max)?;
    let on_disk = Path::new(DISK).join(DISK_WORKSPACE);
    let tracker = tracker(Path::new(DISK), &on_disk, &leaf.join(CGROUP_PROCS));
    let tenant = Arc::new(tenant(&leaf)?);
    let inner: Arc<dyn InnerEnvironment> = Arc::new(Namespaced::build(
        GUEST_USER,
        workspace,
        Path::new(HOSTS),
        Path::new(RUN),
    )?);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let listener = VsockListener::bind(VsockAddr::new(VMADDR_CID_ANY, AGENT_PORT))?;
        let mut accept = async || {
            let (stream, peer) = listener.accept().await?;
            Ok((stream, peer.cid()))
        };
        loop {
            match host_connection(&mut accept).await {
                Ok(stream) => {
                    let (tenant, inner, tracker) = (
                        Arc::clone(&tenant),
                        Arc::clone(&inner),
                        Arc::clone(&tracker),
                    );
                    afg_agent::guest(stream, tenant, inner, tracker, entry.sizes())
                        .serve(workspace)
                        .await?;
                }
                Err(error) if is_transient_accept(&error) => {
                    let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
                    let reason = error.to_string();
                    tracing::warn!(event = "guest_vsock_accept_retry", error_code, reason);
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
    })
}

fn is_transient_accept(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted | io::ErrorKind::WouldBlock
    ) || matches!(
        error.raw_os_error(),
        Some(libc::EMFILE | libc::ENFILE | libc::ENOBUFS | libc::ENOMEM)
    )
}

#[cfg(test)]
#[path = "linux_tests.rs"]
mod tests;
