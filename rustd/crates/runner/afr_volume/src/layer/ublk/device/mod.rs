//! A disk served as a userspace block device (ublk): the device a monitor
//! opens, and the handle that stops it.
//!
//! ```text
//!   add(disk)        a keeper thread serves it ─► /dev/ublkbN shows
//!   settle           the host writes back its cache of the device
//!   forget_cached    the host writes back and drops that cache
//!   remove           write-back ─► STOP_DEV ─► the keeper deletes the device
//!   drop, unremoved  the disk told it is detached ─► STOP_DEV ─► deleted
//! ```
//!
//! The driver fails a dead server's requests only once the queue's ring is
//! closed, and the ring stays open while one thread of the runner lives. A
//! thread that opens the drive while its monitor exits on a read nothing
//! answers waits where no signal reaches it, on the lock the monitor's last
//! close holds, and would keep that ring open for good. So no thread writes
//! back the drive of a disk that ended, and a drive let go any way but
//! [`Served::remove`] ends its disk first: the read fails, the monitor's
//! close returns, and nothing here waits on either.
//!
//! A server that ends under a live device is attached again by the device's
//! keeper (`keeper`). A runner that ends leaves its devices quiesced, each
//! holding its monitor in a read no signal ends. Every device records whom
//! it serves, so the next runner's sweep deletes exactly its own
//! ([`delete_leftovers`]).

use std::os::fd::AsRawFd as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use libublk::ctrl::UblkCtrl;

use self::keeper::Serving;
use crate::disk::DiskBackend;
use crate::error::{Result, detached, device as device_refused};
use crate::layer::{DeviceNode, Served};
use crate::workspace::HostCache;

mod keeper;
mod leftover;
mod queue;
#[cfg(feature = "test-util")]
pub mod testing;

pub(super) use self::leftover::delete_leftovers;

/// The name the keeper's thread carries.
const KEEPER_THREAD: &str = "volume-keeper";
/// The event a device that could not be removed is logged under.
const EVENT_REMOVE_FAILED: &str = "volume_device_remove_failed";
/// The request that drops the host's cache of a block device: `BLKFLSBUF`,
/// `_IO(0x12, 97)` in `linux/fs.h`.
const BLKFLSBUF: libc::c_ulong = 0x1261;

/// What the device's handle, its keeper and its queue share.
#[derive(Debug, Default)]
struct Shared {
    /// The device is being removed: the queue's end is no loss.
    removing: AtomicBool,
    /// A test ended the server as a kill does.
    killed: AtomicBool,
    /// The server ended and was not attached again.
    detached: AtomicBool,
    /// Requests answered.
    served: AtomicU64,
    /// Servers attached again after one ended.
    recovered: AtomicU64,
}

/// One disk served as `/dev/ublkbN`.
#[derive(Debug)]
pub(super) struct Device {
    id: u32,
    /// The disk served, asked whether it ended before it is written back to.
    disk: Arc<dyn DiskBackend>,
    path: PathBuf,
    node: DeviceNode,
    shared: Arc<Shared>,
    keeper: Option<JoinHandle<()>>,
}

impl Device {
    /// Serves `disk` as a new block device, recorded as serving `owner`,
    /// and returns once the kernel shows it. A server that ends under it is
    /// attached again, waiting at most `within` for the driver to let the
    /// old one go.
    ///
    /// # Errors
    /// The driver refused the device, its queue or its start.
    pub(super) fn add(disk: Arc<dyn DiskBackend>, owner: &str, within: Duration) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (started, starting) = mpsc::channel();
        let serving = Serving {
            disk: Arc::clone(&disk),
            shared: Arc::clone(&shared),
            owner: owner.to_owned(),
            within,
        };
        let keeper = std::thread::Builder::new()
            .name(KEEPER_THREAD.to_owned())
            .spawn(move || keeper::keep(&serving, &started))?;
        let (id, path) = match starting.recv() {
            Ok(Ok(shown)) => shown,
            Ok(Err(refused)) => return Err(refused),
            Err(_ended) => return Err(detached()),
        };
        let found = std::fs::metadata(&path)?;
        let node = found.rdev();
        #[cfg(feature = "test-util")]
        testing::serves(owner, id, &shared);
        Ok(Self {
            id,
            disk,
            path,
            node: DeviceNode {
                major: libc::major(node),
                minor: libc::minor(node),
            },
            shared,
            keeper: Some(keeper),
        })
    }

    fn stop(&mut self) -> Result<()> {
        let Some(keeper) = self.keeper.take() else {
            return Ok(());
        };
        // A device no server answers is gone already, its keeper with it.
        if !self.serving() {
            return Ok(());
        }
        // What the monitor wrote and the host still holds reaches the
        // disk before its device goes: a parked sandbox's disk is whole.
        // Until then a server that ends is still attached again. A
        // write-back that fails is told once the device is stopped. A disk
        // that ended closed takes no write, so none is tried.
        let settled = if self.disk.closed() {
            Ok(())
        } else {
            written_back(&self.path)
        };
        self.shared.removing.store(true, Ordering::Release);
        UblkCtrl::new_simple(number(self.id))
            .and_then(|control| control.kill_dev())
            .map_err(device_refused("stop"))?;
        let _ended = keeper.join();
        settled
    }
}

#[async_trait::async_trait]
impl Served for Device {
    fn node(&self) -> DeviceNode {
        self.node
    }

    fn serving(&self) -> bool {
        !self.shared.detached.load(Ordering::Acquire)
    }

    /// Off the runtime's threads, since the write-back waits on the queue.
    async fn forget_cached(&self) -> Result<()> {
        let path = self.path.clone();
        let dropped = tokio::task::spawn_blocking(move || {
            let node = std::fs::File::open(path)?;
            // SAFETY: `node` is an open block device for the length of the
            // call, and the request takes no argument the kernel reads
            // through.
            let dropped = unsafe { libc::ioctl(node.as_raw_fd(), BLKFLSBUF, 0) };
            if dropped == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
        Ok(dropped.await.map_err(std::io::Error::other)??)
    }

    fn remove(mut self: Box<Self>) -> Result<()> {
        self.stop()
    }
}

#[async_trait::async_trait]
impl HostCache for Device {
    /// Off the runtime's threads: the write-back waits on the queue.
    async fn settle(&self) -> Result<()> {
        // A disk that ended takes no write, and its monitor may be exiting
        // on a read the disk failed: its drive is not opened to write back.
        if self.disk.closed() {
            return Err(detached());
        }
        let path = self.path.clone();
        let settled = tokio::task::spawn_blocking(move || written_back(&path));
        settled.await.map_err(std::io::Error::other)?
    }
}

/// Has the host write back its cache of the device at `path`.
fn written_back(path: &Path) -> Result<()> {
    Ok(std::fs::File::open(path)?.sync_all()?)
}

impl Drop for Device {
    /// A device dropped without [`Served::remove`] is removed all the same,
    /// its disk ended first: whoever dropped it parked nothing, and a
    /// request the disk still held would keep its monitor from exiting and
    /// this thread from stopping the drive.
    fn drop(&mut self) {
        if self.keeper.is_some() {
            self.disk.detached();
        }
        if let Err(failure) = self.stop() {
            let (error_code, event) = (failure.code().as_str(), EVENT_REMOVE_FAILED);
            tracing::warn!(error_code, event);
        }
    }
}

/// The device number as the driver's control commands take it.
fn number(id: u32) -> i32 {
    i32::try_from(id).unwrap_or(i32::MAX)
}
