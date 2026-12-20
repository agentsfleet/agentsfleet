//! The release a deploy staged for this host: one image, its release manifest
//! and the manifest's signature side by side in one directory, as
//! `deploy/baremetal/toolbox.sh` lays them out and `scripts/toolbox/build.sh`
//! and cosign name them. The runner verifies that release at boot.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustix::fs::{Mode, OFlags};

use super::{Mounter, Release, TOOLBOX_PREFIX, Toolbox, Toolboxes, image_name};
use crate::error::{Result, ToolboxRefusal, toolbox_refused};

/// Maximum bytes read for a staged manifest or signature file (1 MiB).
const MAX_METADATA_BYTES: u64 = 1024 * 1024;

/// A staged release manifest's name: [`TOOLBOX_PREFIX`], the image's digest,
/// then this.
pub const MANIFEST_SUFFIX: &str = ".json";
/// Its signature's name: the manifest's, then this.
pub const SIGNATURE_SUFFIX: &str = ".sig";

impl<M: Mounter> Toolboxes<M> {
    /// Verifies the one release staged under `incoming`, its manifest checked by
    /// `release` before the image is read. Blocks: it reads the whole image.
    ///
    /// # Errors
    /// `incoming` holds no staged release or more than one, its manifest or
    /// signature cannot be read, or verification refuses the release.
    pub fn verify_incoming(&self, release: &Release, incoming: &Path) -> Result<Arc<Toolbox>> {
        let manifest = staged_manifest(incoming)?;
        let manifest_bytes = read_bounded(&manifest)?;
        let signature_bytes = read_bounded(&signature_of(&manifest))?;
        let verified = release.verify(&manifest_bytes, &signature_bytes)?;
        self.verify(&verified, &incoming.join(image_name(verified.sha256())))
    }
}

/// Reads a regular, non-symlink file capped at [`MAX_METADATA_BYTES`].
fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(rustix::fs::open(path, flags, Mode::empty()).map_err(io::Error::from)?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "staged toolbox metadata is not a regular file",
        )
        .into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_METADATA_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_METADATA_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "staged toolbox metadata exceeds 1 MiB limit",
        )
        .into());
    }
    Ok(bytes)
}

/// The path of the one release manifest under `incoming`.
fn staged_manifest(incoming: &Path) -> Result<PathBuf> {
    let staged = fs::read_dir(incoming)?
        .map(|entry| entry.map(|entry| entry.path()))
        .filter(|path| path.as_ref().map_or(true, |path| is_manifest(path)))
        .collect::<io::Result<Vec<_>>>()?;
    match <[PathBuf; 1]>::try_from(staged) {
        Ok([manifest]) => Ok(manifest),
        Err(staged) => {
            let detail = format!(
                "{} releases are staged in {}; a deploy stages exactly one",
                staged.len(),
                incoming.display()
            );
            Err(toolbox_refused(ToolboxRefusal::Unstaged, detail))
        }
    }
}

/// Whether `path` names a release manifest.
fn is_manifest(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(TOOLBOX_PREFIX) && name.ends_with(MANIFEST_SUFFIX))
}

/// Where the signature over `manifest` is staged.
fn signature_of(manifest: &Path) -> PathBuf {
    let mut name = manifest.as_os_str().to_owned();
    name.push(SIGNATURE_SUFFIX);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests;
