//! A volume served as a userspace block device (ublk): the device a
//! monitor opens, and the handle that stops it.
//!
//! ```text
//!   add(volume)      a keeper thread serves it ─► /dev/ublkbN shows
//!   settle           the host writes back its cache of the device
//!   forget_cached    the host writes back and drops that cache
//!   remove / drop    write-back ─► STOP_DEV ─► the keeper deletes the device
//! ```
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
use crate::error::{Result, detached, device as device_refused};
use crate::{HostCache, Volume};

mod keeper;
mod leftover;
mod queue;
#[cfg(feature = "test-util")]
pub mod testing;

pub use self::leftover::delete_leftovers;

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

/// One volume served as `/dev/ublkbN`.
#[derive(Debug)]
pub struct Device {
    id: u32,
    path: PathBuf,
    numbers: (u32, u32),
    shared: Arc<Shared>,
    keeper: Option<JoinHandle<()>>,
}

impl Device {
    /// Serves `volume` as a new block device, recorded as serving `owner`,
    /// and returns once the kernel shows it. A server that ends under it is
    /// attached again, waiting at most `within` for the driver to let the
    /// old one go.
    ///
    /// # Errors
    /// The driver refused the device, its queue or its start.
    pub fn add(volume: Arc<Volume>, owner: &str, within: Duration) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (started, starting) = mpsc::channel();
        let serving = Serving {
            volume,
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
            path,
            numbers: (libc::major(node), libc::minor(node)),
            shared,
            keeper: Some(keeper),
        })
    }

    /// The device's major and minor numbers, which a jail's node is made
    /// with.
    #[must_use]
    pub const fn numbers(&self) -> (u32, u32) {
        self.numbers
    }

    /// Whether a server still answers it: false once one ended and could
    /// not be attached again.
    #[must_use]
    pub fn serving(&self) -> bool {
        !self.shared.detached.load(Ordering::Acquire)
    }

    /// Writes back and drops the host's own cache of the device, so the
    /// next read of it reaches the volume: what a rewind is followed by.
    /// Off the runtime's threads, since the write-back waits on the queue.
    ///
    /// # Errors
    /// The device could not be opened, or the kernel refused.
    pub async fn forget_cached(&self) -> Result<()> {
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

    /// Stops the server and deletes the device.
    ///
    /// # Errors
    /// The driver refused the stop; the keeper still deletes what it can.
    pub fn remove(mut self) -> Result<()> {
        self.stop()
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
        // volume before its device goes: a parked sandbox's disk is whole.
        // Until then a server that ends is still attached again. A
        // write-back that fails is told once the device is stopped.
        let settled = written_back(&self.path);
        self.shared.removing.store(true, Ordering::Release);
        UblkCtrl::new_simple(number(self.id))
            .and_then(|control| control.kill_dev())
            .map_err(device_refused("stop"))?;
        let _ended = keeper.join();
        settled
    }
}

#[async_trait::async_trait]
impl HostCache for Device {
    /// Off the runtime's threads: the write-back waits on the queue.
    async fn settle(&self) -> Result<()> {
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
    /// A device dropped without [`Device::remove`] is removed all the same.
    fn drop(&mut self) {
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
