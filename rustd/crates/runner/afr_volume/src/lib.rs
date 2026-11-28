//! A run's workspace as a host block device.
//!
//! ```text
//!   guest ─► vdb ─► monitor ─► /dev/ublkbN ─► Device ─► Volume
//!   read    the cache holds the chunk ─► its bytes
//!           it does not ─► one object fetched and checked ─► cached ─► its bytes
//!   write   the local sparse file; the chunk is marked written
//!   flush   the file synced
//!   save    switch: the written chunks fixed, a new record begun   under the pause
//!           each fixed chunk read as it stood, though written since   after it
//!   restore a generation staged, adopted in place of the cache, read lazily
//! ```
//!
//! [`Volume`] is the disk: a sparse file the size of the run's disk limit,
//! which chunks of it the host holds, which were written since the last
//! save, and the saved generation the rest are fetched from. It runs
//! anywhere, so its rules are proved without a kernel. `Device` serves one as
//! a userspace block device (ublk) through `libublk`, on Linux alone: the
//! queue thread answers each request from the volume, and a server that ends
//! under a live device is re-attached or the device ends closed.
//!
//! A chunk is [`af_chunk_store::BLOCK_BYTES`] long. A fetched chunk reaches
//! the device only after its source checked it; one that fails ends the
//! volume closed, so no later read is served around the hole.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod error;

mod cache;
mod chunks;
#[cfg(target_os = "linux")]
mod device;
mod probe;
mod volume;
mod workspace;

#[cfg(all(target_os = "linux", feature = "test-util"))]
pub use self::device::testing;
#[cfg(target_os = "linux")]
pub use self::device::{Device, delete_leftovers};
pub use self::error::{Error, Result};
pub use self::probe::{CONTROL_PATH, MODULE, loaded};
pub use self::volume::{Counted, Quiesce, Staged, Volume};
pub use self::workspace::{BlockVolume, HostCache};
