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
//! anywhere, so its rules are proved without a kernel.
//!
//! Storage is three seams, each a trait whose calls pass named structs, so
//! one side is replaced without the others changing:
//!
//! ```text
//!   BlockLayer / Served   how a disk reaches a monitor as a drive   layer: ublk
//!   DiskBackend           what a layer serves                       Volume
//!   ChunkSource / Store   where a disk's chunks are read and saved  af_chunk_store
//! ```
//!
//! The runner's file picks the layer and the chunk size under `[volume]`
//! ([`VolumeTuning`]). The ublk layer serves a disk as a userspace block
//! device through `libublk`, on Linux alone: its queue thread answers each
//! request from the disk, and a server that ends under a live device is
//! attached again or the disk ends closed.
//!
//! A chunk is as long as the volume's workspace was first saved with:
//! [`af_chunk_store::BLOCK_BYTES`] unless the runner's file says otherwise. A
//! fetched chunk reaches the device only after its source checked it; one
//! that fails ends the volume closed, so no later read is served around the
//! hole.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod disk;
pub mod error;
pub mod layer;

mod cache;
mod chunks;
mod tuning;
mod volume;
mod workspace;

pub use self::disk::{Completed, DiskBackend, DiskInfo, Request, Signal, Status, Submitted};
pub use self::error::{Error, Result};
#[cfg(all(target_os = "linux", feature = "test-util"))]
pub use self::layer::ublk::testing;
pub use self::layer::{Attach, BlockLayer, DeviceNode, Layer, Served, layer};
pub use self::tuning::VolumeTuning;
pub use self::volume::{Counted, Quiesce, Staged, Volume};
pub use self::workspace::{BlockVolume, HostCache};
