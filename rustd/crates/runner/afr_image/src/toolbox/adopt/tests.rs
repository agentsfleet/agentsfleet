//! Which loop device is the verified image: its file's device and inode, read
//! only, from the top, all of it.
#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::io::Cursor;
use std::path::Path;

use procfs_core::FromBufRead as _;
use procfs_core::process::MountInfos;

use super::{backing_mismatch, judged};
use crate::toolbox::loop_device::{Backing, LO_FLAGS_DIRECT_IO, LO_FLAGS_READ_ONLY};

/// The verified image's device and inode.
const IMAGE: (u64, u64) = (0x0803, 4242);

/// A loop device backed by `file`, otherwise as verification attaches one.
fn attached(file: (u64, u64)) -> Backing {
    Backing {
        file,
        flags: LO_FLAGS_READ_ONLY,
        offset: 0,
        size_limit: 0,
    }
}

#[test]
fn should_take_a_read_only_loop_device_of_the_whole_verified_file() {
    assert_eq!(backing_mismatch(&attached(IMAGE), IMAGE), None);
}

#[test]
fn should_refuse_a_loop_device_of_another_file() {
    let other_inode = attached((IMAGE.0, IMAGE.1 + 1));
    let other_device = attached((rustix::fs::makedev(9, 3), IMAGE.1));

    for backing in [other_inode, other_device] {
        assert_eq!(
            backing_mismatch(&backing, IMAGE).as_deref(),
            Some("a loop device of another file"),
            "{backing:?}"
        );
    }
}

#[test]
fn should_refuse_a_writable_loop_device_or_one_showing_part_of_its_file() {
    let writable = Backing {
        flags: 0,
        ..attached(IMAGE)
    };
    let offset = Backing {
        offset: 512,
        ..attached(IMAGE)
    };
    let cut = Backing {
        size_limit: 4096,
        ..attached(IMAGE)
    };

    for backing in [writable, offset, cut] {
        assert_eq!(
            backing_mismatch(&backing, IMAGE).as_deref(),
            Some("a loop device that is writable or shows part of its file"),
            "{backing:?}"
        );
    }
}

/// A toolbox the previous runner attached with direct I/O is the same
/// read-only device of the whole file, so it is adopted as a buffered one is.
#[test]
fn test_direct_io_toolbox_is_adopted() {
    let direct = Backing {
        flags: LO_FLAGS_READ_ONLY | LO_FLAGS_DIRECT_IO,
        ..attached(IMAGE)
    };

    assert_eq!(backing_mismatch(&direct, IMAGE), None);
}

/// What the kernel lists, from the lines a test writes.
fn listing(lines: &str) -> MountInfos {
    MountInfos::from_buf_read(Cursor::new(lines)).unwrap()
}

/// A directory the kernel lists no mount at is not the verified image,
/// whatever its name says.
#[test]
fn test_a_directory_with_no_mount_is_not_the_verified_image() {
    let elsewhere = listing("36 35 0:40 / /somewhere/else ro,nosuid,nodev - erofs /dev/loop9 ro\n");

    let found = judged(&elsewhere, Path::new("/not/mounted"), IMAGE).unwrap();

    assert_eq!(found.as_deref(), Some("the kernel lists no mount there"));
}

/// An erofs mount of a whole file system, read-only and with nothing mounted
/// beneath it, that is not on a loop device is not the verified image: the
/// device it is on is named.
#[test]
fn test_a_mount_that_is_not_on_a_loop_device_is_not_the_verified_image() {
    let dir = tempfile::tempdir().unwrap();
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    let mounted = listing(&format!(
        "36 35 0:40 / {} ro,nosuid,nodev - erofs /dev/sda1 ro\n",
        canonical.display()
    ));

    let found = judged(&mounted, &canonical, IMAGE).unwrap().unwrap();

    assert!(found.starts_with("on device "), "{found}");
    assert!(found.ends_with(", not a loop device"), "{found}");
}
