//! The disk a block layer serves: one request in, one completion out.
//!
//! ```text
//!   layer ─► submit(token, request) ─► Done(completed)   answered on the calling thread
//!                                  └► Pending            kept; its answer comes through
//!                                                        completions, after the signal
//!   quiesce ─► flush          every completed write is on the host's disk
//!   grow    ─► resize_grow    between requests, never with one in flight
//!   no server left, or the sandbox ends ─► detached   the disk serves and saves
//!                                                      nothing more; closed() says so
//! ```
//!
//! A request owns its buffer, so a backend may keep it across threads, and
//! its completion hands the request back, a read's bytes in its buffer. A
//! layer and a backend share nothing else: a layer is held to the disk
//! through this trait alone, and a backend never learns which layer serves
//! it.

use std::sync::{Condvar, Mutex, PoisonError};

use crate::error::Result;

/// What a layer tells its monitor about a disk; only a grow changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskInfo {
    /// The disk's length, in bytes.
    pub capacity_bytes: u64,
    /// Whether a write to it is refused.
    pub read_only: bool,
    /// The span a discard frees whole, in bytes.
    pub discard_alignment_bytes: u64,
}

/// One request, and the buffer it owns.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    /// Fills `buf` from `offset`.
    In {
        /// Where the read starts.
        offset: u64,
        /// What the read fills, whole.
        buf: Vec<u8>,
    },
    /// Writes `buf` at `offset`.
    Out {
        /// Where the write starts.
        offset: u64,
        /// What is written, whole.
        buf: Vec<u8>,
        /// Whether the write is on the host's disk before it completes.
        sync: bool,
    },
    /// Has every completed write reach the host's disk.
    Flush,
    /// Frees `len` bytes at `offset`, which then read as zeros.
    Discard {
        /// Where the freed span starts.
        offset: u64,
        /// How long it is.
        len: u64,
    },
}

/// How a request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// It was served.
    Done,
    /// It was refused, and nothing of it reaches the monitor.
    Failed,
}

/// A finished request.
#[derive(Debug, PartialEq, Eq)]
pub struct Completed {
    /// The token it was submitted under.
    pub token: u32,
    /// How it ended.
    pub status: Status,
    /// The request, a read's bytes in its buffer.
    pub request: Request,
}

/// How a backend answered [`DiskBackend::submit`].
#[derive(Debug, PartialEq, Eq)]
pub enum Submitted {
    /// The request finished on the calling thread.
    Done(Completed),
    /// The backend kept the request: it arrives through
    /// [`DiskBackend::completions`] once the backend's signal is raised.
    Pending,
}

/// Raised by a backend each time a request it kept finishes; a layer waits
/// on it rather than polling.
#[derive(Debug, Default)]
pub struct Signal {
    raised: Mutex<u64>,
    woken: Condvar,
}

impl Signal {
    /// How many times it was raised.
    #[must_use]
    pub fn count(&self) -> u64 {
        *self.raised.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Raises it, waking every waiter.
    pub fn raise(&self) {
        let mut raised = self.raised.lock().unwrap_or_else(PoisonError::into_inner);
        *raised = raised.wrapping_add(1);
        drop(raised);
        self.woken.notify_all();
    }

    /// Returns once it was raised since `seen`, a count read before the
    /// wait began, so a raise between the two is never missed.
    pub fn wait_past(&self, seen: u64) {
        let raised = self.raised.lock().unwrap_or_else(PoisonError::into_inner);
        let waited = self.woken.wait_while(raised, |raised| *raised == seen);
        drop(waited.unwrap_or_else(PoisonError::into_inner));
    }
}

/// A disk behind a block layer.
pub trait DiskBackend: Send + Sync + std::fmt::Debug {
    /// What the disk is now.
    fn disk_info(&self) -> DiskInfo;

    /// Grows the disk to `bytes` and answers what it then is.
    ///
    /// # Errors
    /// `bytes` is shorter than the disk, or the disk cannot grow now.
    fn resize_grow(&self, bytes: u64) -> Result<DiskInfo>;

    /// Submits `request` under `token`, which no other request in flight
    /// carries.
    fn submit(&self, token: u32, request: Request) -> Submitted;

    /// Moves every finished request it kept into `out`, without waiting.
    fn completions(&self, out: &mut Vec<Completed>);

    /// What it raises when a kept request finishes; one that answers every
    /// request on the calling thread never raises it.
    fn signal(&self) -> &Signal;

    /// Has every completed write reach the host's disk: what a quiesce
    /// asks before it fixes what a save reads.
    ///
    /// # Errors
    /// The disk would not sync.
    fn flush(&self) -> Result<()>;

    /// Told that no server answers the disk's device any more, or that its
    /// sandbox is ending: nothing more is served or saved from it, and a
    /// request it still holds fails now.
    fn detached(&self);

    /// Whether the disk ended closed: a layer writes nothing back to one
    /// that did.
    fn closed(&self) -> bool;
}

/// Submits `request` to `disk` and waits for its completion.
///
/// A backend that answers on the calling thread is done at once; one that
/// keeps the request is waited for on its signal. A layer that serves one
/// request at a time answers each through this.
pub fn answered(disk: &dyn DiskBackend, token: u32, request: Request) -> Completed {
    if let Submitted::Done(completed) = disk.submit(token, request) {
        return completed;
    }
    let mut finished = Vec::new();
    loop {
        let seen = disk.signal().count();
        disk.completions(&mut finished);
        if let Some(found) = finished.iter().position(|done| done.token == token) {
            return finished.swap_remove(found);
        }
        disk.signal().wait_past(seen);
    }
}

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
