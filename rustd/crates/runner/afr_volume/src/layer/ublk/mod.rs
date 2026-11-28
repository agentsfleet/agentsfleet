//! The ublk layer: a disk served as `/dev/ublkbN`, a userspace block device
//! whose server is a thread of the runner.
//!
//! ```text
//!   ready     /dev/ublk-control is there: `ublk_drv` is loaded
//!   attach    a keeper thread serves the disk ─► /dev/ublkbN shows
//!   a server that ends   attached again by the keeper, or the disk is detached
//!   a runner that ends   its devices stay, quiesced ─► delete_leftovers(owner)
//! ```
//!
//! What the layer needs of its host is one kernel module. Loading it is the
//! host's setup, the runner unit's `modprobe ublk_drv`; the layer only
//! reads whether the driver's control device is there, and a host without
//! it is refused at boot naming `ublk`. Linux alone serves a device, so
//! elsewhere the layer is never ready and attaches nothing.

use std::os::unix::fs::FileTypeExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Attach, BlockLayer, Served};
use crate::disk::DiskBackend;
use crate::error::Result;

#[cfg(target_os = "linux")]
mod device;

#[cfg(all(target_os = "linux", feature = "test-util"))]
pub use self::device::testing;

/// What a boot's refusal names on a host without the block driver.
pub const MECHANISM: &str = "ublk";
/// The driver's control device, which is there once `ublk_drv` is loaded.
pub const CONTROL_PATH: &str = "/dev/ublk-control";

/// Whether the block driver is loaded: `control` is its control device.
#[must_use]
pub fn loaded(control: &Path) -> bool {
    std::fs::metadata(control).is_ok_and(|found| found.file_type().is_char_device())
}

/// The ublk layer, reading whether its driver is loaded at `control`.
#[derive(Debug, Clone)]
pub struct Ublk {
    control: PathBuf,
}

impl Ublk {
    /// The layer whose driver's control device is `control`.
    #[must_use]
    pub const fn at(control: PathBuf) -> Self {
        Self { control }
    }
}

impl Default for Ublk {
    fn default() -> Self {
        Self::at(PathBuf::from(CONTROL_PATH))
    }
}

impl BlockLayer for Ublk {
    fn mechanism(&self) -> &'static str {
        MECHANISM
    }

    fn ready(&self) -> bool {
        loaded(&self.control)
    }

    #[cfg(target_os = "linux")]
    fn attach(&self, disk: Arc<dyn DiskBackend>, attach: Attach<'_>) -> Result<Box<dyn Served>> {
        let device = device::Device::add(disk, attach.owner, attach.recover_within)?;
        Ok(Box::new(device))
    }

    /// No kernel but Linux serves a userspace block device.
    #[cfg(not(target_os = "linux"))]
    fn attach(&self, _disk: Arc<dyn DiskBackend>, _attach: Attach<'_>) -> Result<Box<dyn Served>> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported).into())
    }

    #[cfg(target_os = "linux")]
    fn delete_leftovers(&self, owner: &str) -> usize {
        device::delete_leftovers(owner)
    }

    #[cfg(not(target_os = "linux"))]
    fn delete_leftovers(&self, _owner: &str) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{CONTROL_PATH, MECHANISM, Ublk, loaded};
    use crate::layer::BlockLayer as _;

    /// A host whose control device is absent, or is some other file, has no
    /// driver loaded; a character device there is one. The layer answers
    /// the same from the path it was given, and names itself `ublk`.
    #[test]
    fn a_host_without_the_control_device_has_no_driver_loaded() {
        assert!(!loaded(&PathBuf::from("/nonexistent/ublk-control")));
        assert!(
            !loaded(&PathBuf::from("/")),
            "a directory is no control device"
        );
        assert!(
            loaded(&PathBuf::from("/dev/null")),
            "a character device is one"
        );
        assert_eq!((MECHANISM, CONTROL_PATH), ("ublk", "/dev/ublk-control"));
        assert!(Ublk::at(PathBuf::from("/dev/null")).ready());
        let absent = Ublk::at(PathBuf::from("/nonexistent/ublk-control"));
        assert!(!absent.ready() && absent.mechanism() == "ublk");
    }

    /// Off Linux the layer serves nothing: an attach is refused and no
    /// leftover is found.
    #[cfg(not(target_os = "linux"))]
    #[test]
    #[expect(
        clippy::unwrap_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
    )]
    fn the_layer_attaches_nothing_off_linux() {
        use std::sync::Arc;
        use std::time::Duration;

        use crate::layer::Attach;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.img");
        std::fs::write(&path, [0; 512]).unwrap();
        let chunk = af_chunk_store::ChunkBytes::default();
        let disk = crate::Volume::open(&path, chunk).unwrap();
        let attach = Attach {
            owner: "sandbox",
            recover_within: Duration::ZERO,
        };

        let layer = Ublk::default();

        layer.attach(Arc::new(disk), attach).unwrap_err();
        assert_eq!(layer.delete_leftovers("sandbox"), 0);
    }
}
