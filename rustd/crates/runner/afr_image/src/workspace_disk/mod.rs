//! One run's workspace: a sparse ext4 image, sized to its limit, which a
//! microVM engine attaches as its guest's data drive.
//!
//! A block image rather than a quota on the host's file system, so it works on
//! any host and a full disk answers `ENOSPC` inside the sandbox.

use std::fs;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::host::HostTools;

/// Readable and writable by its owner alone: the raw image is every file the
/// run wrote.
const IMAGE_MODE: u32 = 0o600;

/// How an image's blocks are cached on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caching {
    /// Its loop device reads and writes the image directly: the blocks are
    /// cached once.
    Direct,
    /// The host's page cache holds the image's blocks as well: the backing
    /// file system refused direct I/O.
    Buffered,
}

impl Caching {
    /// The spelling a log field carries.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Buffered => "buffered",
        }
    }
}

/// Makes and formats a sparse `bytes`-byte ext4 image at `image`.
///
/// The image is readable by its owner alone and its root writable by `owner`:
/// a workspace disk no host mounts, which a microVM engine attaches as its
/// guest's data drive.
///
/// # Errors
/// The file exists already, cannot be made or sized, or `mke2fs` fails.
pub async fn format_image(
    tools: &HostTools,
    image: &Path,
    bytes: u64,
    owner: (u32, u32),
) -> Result<()> {
    let path = image.to_owned();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(IMAGE_MODE)
            .open(&path)?;
        if let Err(error) = file.set_len(bytes) {
            let _removed = fs::remove_file(&path);
            return Err(error);
        }
        Ok(())
    })
    .await??;
    let mut guard = RemoveOnDrop(Some(image.to_owned()));
    tools.format_ext4(image, owner).await?;
    guard.0 = None;
    Ok(())
}

/// Removes a partially formatted image if formatting fails or is cancelled.
struct RemoveOnDrop(Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _removed = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests;
