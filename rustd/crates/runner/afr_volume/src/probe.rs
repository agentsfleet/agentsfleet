//! Whether this host can serve a volume as a block device at all.

use std::os::unix::fs::FileTypeExt as _;
use std::path::Path;

/// The mechanism a host without the block driver lacks, as a boot's refusal
/// names it.
pub const MODULE: &str = "ublk";
/// The driver's control device, which is there once `ublk_drv` is loaded.
pub const CONTROL_PATH: &str = "/dev/ublk-control";

/// Whether the block driver is loaded: `control` is its control device.
#[must_use]
pub fn loaded(control: &Path) -> bool {
    std::fs::metadata(control).is_ok_and(|found| found.file_type().is_char_device())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{CONTROL_PATH, MODULE, loaded};

    /// A host whose control device is absent, or is some other file, has no
    /// driver loaded; a character device there is one.
    #[test]
    fn a_host_without_the_control_device_has_no_driver_loaded() {
        assert!(!loaded(Path::new("/nonexistent/ublk-control")));
        assert!(!loaded(Path::new("/")), "a directory is no control device");
        assert!(loaded(Path::new("/dev/null")), "a character device is one");
        assert_eq!((MODULE, CONTROL_PATH), ("ublk", "/dev/ublk-control"));
    }
}
