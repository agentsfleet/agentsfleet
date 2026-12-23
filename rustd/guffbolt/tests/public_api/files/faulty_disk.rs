//! A disk that fails the file tools partway.

use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

/// [`LocalEnv`] over the desk, with the faults a case sets.
#[derive(Debug)]
pub(super) struct Faulty {
    env: LocalEnv,
    refuses_changes: bool,
    unreadable_once_written: Option<&'static str>,
    wrote: AtomicBool,
}

/// What the failing disk says.
pub(super) const FAILING: &str = "the disk is failing";

/// The failing disk's answer.
fn refused<'a, T: Send + 'a>() -> EnvFuture<'a, T> {
    let failure = EnvError::new(EnvErrorKind::Unavailable, FAILING);
    Box::pin(std::future::ready(Err(failure)))
}

impl Faulty {
    /// `desk`'s disk, with no fault yet.
    pub(super) fn over(desk: &Desk) -> Self {
        Self {
            env: LocalEnv::new(desk.path("")).expect("the directory exists"),
            refuses_changes: false,
            unreadable_once_written: None,
            wrote: AtomicBool::new(false),
        }
    }

    /// The same, every write and removal refused, as on a full disk.
    pub(super) fn refusing_changes(mut self) -> Self {
        self.refuses_changes = true;
        self
    }

    /// The same, `path` unreadable once anything was written.
    pub(super) fn losing(mut self, path: &'static str) -> Self {
        self.unreadable_once_written = Some(path);
        self
    }
}

impl Env for Faulty {
    fn root(&self) -> &str {
        self.env.root()
    }

    fn spawn<'a>(&'a self, spawn: &'a Spawn) -> EnvFuture<'a, Process> {
        self.env.spawn(spawn)
    }

    fn write(&self, process: ProcessId, data: bytes::Bytes) -> EnvFuture<'_, ()> {
        self.env.write(process, data)
    }

    fn kill(&self, process: ProcessId) -> EnvFuture<'_, ()> {
        self.env.kill(process)
    }

    fn read_file<'a>(&'a self, path: &'a str, max_bytes: u64) -> EnvFuture<'a, FileContent> {
        let lost = self.unreadable_once_written == Some(path);
        if lost && self.wrote.load(Ordering::SeqCst) {
            return refused();
        }
        self.env.read_file(path, max_bytes)
    }

    fn write_file<'a>(&'a self, path: &'a str, data: bytes::Bytes) -> EnvFuture<'a, ()> {
        if self.refuses_changes {
            return refused();
        }
        self.wrote.store(true, Ordering::SeqCst);
        self.env.write_file(path, data)
    }

    fn delete_file<'a>(&'a self, path: &'a str) -> EnvFuture<'a, ()> {
        if self.refuses_changes {
            return refused();
        }
        self.env.delete_file(path)
    }

    fn list_dir<'a>(&'a self, path: &'a str) -> EnvFuture<'a, Listing> {
        self.env.list_dir(path)
    }

    fn search<'a>(&'a self, search: &'a Search) -> EnvFuture<'a, Found> {
        self.env.search(search)
    }
}
