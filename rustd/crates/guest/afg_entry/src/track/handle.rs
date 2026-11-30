//! File handles: the kernel's own name for an inode, which an event carries
//! in place of a path and which opens the inode wherever its names are now.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd as _, BorrowedFd, FromRawFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use crate::error::Result;

/// The most bytes a handle's opaque part holds: the kernel's
/// `MAX_HANDLE_SZ`.
const OPAQUE_MAX: usize = libc::MAX_HANDLE_SZ.cast_unsigned() as usize;

/// One handle: its type and the bytes only its file system reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Handle {
    kind: i32,
    opaque: Vec<u8>,
}

/// A handle as the kernel's calls take one: `struct file_handle` with room
/// for the largest.
#[repr(C)]
struct Raw {
    bytes: u32,
    kind: i32,
    opaque: [u8; OPAQUE_MAX],
}

impl Handle {
    /// The handle of type `kind` whose bytes are `opaque`; none when they
    /// are more than any handle holds.
    pub(super) fn new(kind: i32, opaque: &[u8]) -> Option<Self> {
        (opaque.len() <= OPAQUE_MAX).then(|| Self {
            kind,
            opaque: opaque.to_owned(),
        })
    }

    /// The handle of the file `link` names, a link followed: what a
    /// `/proc` link to a process's open or mapped file leads to. None when
    /// the link is gone, as one of a process that ended is.
    pub(super) fn of(link: &Path) -> Result<Option<Self>> {
        let link = CString::new(link.as_os_str().as_bytes()).map_err(io::Error::from)?;
        let mut raw = Raw {
            bytes: libc::MAX_HANDLE_SZ.cast_unsigned(),
            kind: 0,
            opaque: [0; OPAQUE_MAX],
        };
        let mut mount = 0;
        // SAFETY: `link` is a NUL-terminated string, `raw` is a `struct
        // file_handle` with the room its `bytes` field claims, and `mount`
        // is a live integer; the kernel writes only within both.
        let asked = unsafe {
            libc::name_to_handle_at(
                libc::AT_FDCWD,
                link.as_ptr(),
                (&raw mut raw).cast(),
                &raw mut mount,
                libc::AT_SYMLINK_FOLLOW,
            )
        };
        if asked != 0 {
            let failure = io::Error::last_os_error();
            return if failure.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(failure.into())
            };
        }
        // The kernel never answers more bytes than the buffer it was given.
        let length = usize::try_from(raw.bytes).unwrap_or(usize::MAX);
        let opaque = raw.opaque.iter().take(length).copied().collect();
        Ok(Some(Self {
            kind: raw.kind,
            opaque,
        }))
    }

    /// Opens what the handle names, as a path alone, through the mount
    /// `disk` is on; none when it names nothing any more.
    pub(super) fn open(&self, disk: BorrowedFd<'_>) -> Result<Option<OwnedFd>> {
        let mut raw = Raw {
            bytes: u32::try_from(self.opaque.len()).unwrap_or(u32::MAX),
            kind: self.kind,
            opaque: [0; OPAQUE_MAX],
        };
        for (into, from) in raw.opaque.iter_mut().zip(&self.opaque) {
            *into = *from;
        }
        // SAFETY: `raw` is a `struct file_handle` holding the bytes its
        // `bytes` field claims, which the kernel only reads.
        let opened = unsafe {
            libc::open_by_handle_at(
                disk.as_raw_fd(),
                (&raw mut raw).cast(),
                libc::O_PATH | libc::O_CLOEXEC,
            )
        };
        if opened >= 0 {
            // SAFETY: the call just returned this descriptor, which nothing
            // else owns.
            return Ok(Some(unsafe { OwnedFd::from_raw_fd(opened) }));
        }
        let failure = io::Error::last_os_error();
        if failure.raw_os_error() == Some(libc::ESTALE) {
            Ok(None)
        } else {
            Err(failure.into())
        }
    }
}
