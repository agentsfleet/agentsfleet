//! The inner environments the guest agent is served with in these tests,
//! and a client of an agent that serves one.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use af_guest_wire::Sizes;
use afg_agent::{Entry, InnerEnvironment, Server};
use afr_guest_client::Client;
use rustix::io::Errno;

/// An inner environment that counts its renewals and each time a forking
/// thread was put back, remembers where each process was to work, lets each
/// in or refuses it, and holds the hosts file it was given last in place of
/// its own.
#[derive(Debug, Default)]
pub(crate) struct Fake {
    /// What its disk was asked, in order.
    pub(crate) disk: Mutex<Vec<&'static str>>,
    /// Whether it mounts a disk it can take away.
    pub(crate) mounts: bool,
    /// Whether its disk refuses to unmount.
    pub(crate) busy: bool,
    /// What a renewal waits on before it answers, when a test holds one.
    pub(crate) renewing: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    pub(crate) renewed: AtomicUsize,
    pub(crate) left: AtomicUsize,
    pub(crate) entered: Mutex<Vec<PathBuf>>,
    pub(crate) refuses: bool,
    pub(crate) hosts: Mutex<String>,
}

impl InnerEnvironment for Fake {
    fn entry(&self, cwd: &Path) -> io::Result<Entry> {
        self.entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(cwd.to_owned());
        let refuses = self.refuses;
        // A raw error, built without allocating, as an entry's must be.
        Ok(Box::new(move || {
            if refuses {
                Err(Errno::PERM.into())
            } else {
                Ok(())
            }
        }))
    }

    fn leave(&self) -> io::Result<()> {
        self.left.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn renew(&self) -> io::Result<()> {
        self.renewed.fetch_add(1, Ordering::SeqCst);
        let held = self
            .renewing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(held) = held {
            let _released = held.recv();
        }
        Ok(())
    }

    fn hosts(&self, file: &str) -> io::Result<()> {
        file.clone_into(&mut self.hosts.lock().unwrap_or_else(PoisonError::into_inner));
        Ok(())
    }

    fn detach(&self) -> io::Result<()> {
        if !self.mounts {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.asked("detach");
        if self.busy {
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        Ok(())
    }

    fn attach(&self) -> io::Result<()> {
        if !self.mounts {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.asked("attach");
        Ok(())
    }
}

impl Fake {
    fn asked(&self, call: &'static str) {
        self.disk
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call);
    }
}

/// An inner environment that keeps every default: it mounts no disk.
#[derive(Debug)]
pub(crate) struct Diskless;

impl InnerEnvironment for Diskless {
    fn entry(&self, _cwd: &Path) -> io::Result<Entry> {
        Ok(Box::new(|| Ok(())))
    }

    fn leave(&self) -> io::Result<()> {
        Ok(())
    }

    fn renew(&self) -> io::Result<()> {
        Ok(())
    }

    fn hosts(&self, _file: &str) -> io::Result<()> {
        Ok(())
    }
}

/// A client of `server`, which serves `root` on the far end of a socket
/// pair.
pub(crate) fn serving(
    server: impl FnOnce(tokio::net::UnixStream) -> Server,
    root: &Path,
) -> Client {
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    theirs.set_nonblocking(true).unwrap();
    let root = root.to_owned();
    let server = server(tokio::net::UnixStream::from_std(theirs).unwrap());
    tokio::spawn(async move { server.serve(&root).await });
    Client::connected(ours, Sizes::DEFAULT).unwrap()
}
