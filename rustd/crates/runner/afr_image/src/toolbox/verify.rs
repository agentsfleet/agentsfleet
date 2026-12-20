//! Verification by descriptor: the published image opened once, checked, hashed
//! and attached through that one descriptor, then mounted.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use af_core::error_code::{Coded as _, Logged};
use af_crypto::digest::Sha256Writer;
use afr_engine::MECHANISM_TOOLBOX_FILESYSTEM as EROFS;
use rustix::fs::FileType;
use rustix::mount::MountFlags;

use super::adopt;
use super::{Manifest, Toolbox, loop_device};
use crate::error::{Result, ToolboxRefusal, toolbox_refused};
use crate::workspace_disk::Caching;

/// How much of an image one read takes while it is hashed: images run to
/// gigabytes, and the hash reads through this buffer rather than its own.
const HASH_BUFFER_BYTES: usize = 1024 * 1024;
/// The event a verification's start is logged under.
const EVENT_VERIFY_STARTED: &str = "sandbox_toolbox_verify_started";
/// The event a mounted, verified toolbox is logged under.
const EVENT_VERIFY_COMPLETED: &str = "sandbox_toolbox_verify_completed";
/// The event a toolbox that was not verified is logged under.
const EVENT_VERIFY_FAILED: &str = "sandbox_toolbox_verify_failed";

impl Toolbox {
    /// Verifies the published image at `image`, which `manifest` names, and
    /// mounts it at `<mounts>/<digest>`: opened once without following a
    /// link, checked to be a regular file of the manifest's length, hashed
    /// through that descriptor, attached read-only to a loop device from the
    /// same descriptor, and mounted `ro,nosuid,nodev`. A mount already there is
    /// adopted only when it is this file, mounted that way.
    ///
    /// # Errors
    /// A refusal naming the check the image failed, or a mount the kernel
    /// would not make; nothing stays mounted then.
    pub async fn verify(manifest: &Manifest, image: &Path, mounts: &Path) -> Result<Self> {
        let (manifest, image, mounts) = (manifest.clone(), image.to_owned(), mounts.to_owned());
        tokio::task::spawn_blocking(move || Self::verify_now(&manifest, &image, &mounts)).await?
    }

    /// [`Self::verify`], on the calling thread: it reads the whole image. The
    /// verification's start and its end are logged here, so the registry's path
    /// logs them as the async one does.
    pub(crate) fn verify_now(manifest: &Manifest, image: &Path, mounts: &Path) -> Result<Self> {
        let digest = manifest.sha256();
        let event = EVENT_VERIFY_STARTED;
        tracing::info!(digest, event);
        logged(digest, Self::mount_verified(manifest, image, mounts))
    }

    /// The checks, the attach and the mount [`Self::verify_now`] logs around,
    /// and how the attached device caches the image; none for a mount the
    /// last runner left, adopted as it is.
    fn mount_verified(
        manifest: &Manifest,
        image: &Path,
        mounts: &Path,
    ) -> Result<(Self, Option<Caching>)> {
        let file = open_image(image)?;
        let stat = rustix::fs::fstat(&file)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(toolbox_refused(
                ToolboxRefusal::NotAFile,
                "not a regular file",
            ));
        }
        manifest.check_length(u64::try_from(stat.st_size).unwrap_or(0))?;
        let digest = sha256_of(&file)?;
        manifest.check_digest(&digest)?;
        let toolbox = Self {
            root: mounts.join(&digest),
            digest,
        };
        if adopt::adopt(&toolbox.root, (stat.st_dev, stat.st_ino))? {
            return Ok((toolbox, None));
        }
        fs::create_dir_all(&toolbox.root)?;
        let attached = match loop_device::attach(&file) {
            Ok(attached) => attached,
            Err(error) => {
                let _removed = fs::remove_dir(&toolbox.root);
                return Err(error);
            }
        };
        let flags = MountFlags::RDONLY | MountFlags::NOSUID | MountFlags::NODEV;
        if let Err(error) = rustix::mount::mount(&attached.node, &toolbox.root, EROFS, flags, None)
        {
            let _removed = fs::remove_dir(&toolbox.root);
            return Err(error.into());
        }
        Ok((toolbox, Some(attached.caching)))
    }

    /// Detaches the host's mount of the image and removes its mount point;
    /// the loop device detaches itself as the mount lets go. Sandboxes
    /// already started keep their own bind of it.
    ///
    /// # Errors
    /// The kernel refuses the unmount, or the mount point cannot be removed.
    pub fn unmount(&self) -> Result<()> {
        crate::mounts::unmount(&self.root, false)?;
        Ok(fs::remove_dir(&self.root)?)
    }
}

/// Logs how the verification of `digest` ended, with the caching its device took
/// or the refusal and its reason, and hands back the toolbox.
pub(super) fn logged(
    digest: &str,
    verified: Result<(Toolbox, Option<Caching>)>,
) -> Result<Toolbox> {
    match &verified {
        Ok((_toolbox, caching)) => {
            // Absent for a mount adopted from the last runner: this one
            // attached nothing, so it read no flags back.
            let caching = caching.map(Caching::as_str);
            let event = EVENT_VERIFY_COMPLETED;
            tracing::info!(digest, caching, event);
        }
        Err(error) => {
            let Logged { error_code, reason } = error.logged();
            let refusal = error.toolbox_refusal().map(ToolboxRefusal::as_str);
            let event = EVENT_VERIFY_FAILED;
            tracing::error!(digest, error_code, refusal, reason, event);
        }
    }
    verified.map(|(toolbox, _caching)| toolbox)
}

/// `image`, opened for reading without following a link and without waiting
/// on a pipe someone put there.
fn open_image(image: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(image)
        .map_err(|refused| {
            if refused.raw_os_error() == Some(libc::ELOOP) {
                toolbox_refused(ToolboxRefusal::NotAFile, "a symbolic link")
            } else {
                refused.into()
            }
        })
}

/// The SHA-256 of everything `file` holds, read through its descriptor.
pub(super) fn sha256_of(file: &File) -> Result<String> {
    let mut hasher = Sha256Writer::new(io::sink());
    io::copy(
        &mut BufReader::with_capacity(HASH_BUFFER_BYTES, file),
        &mut hasher,
    )?;
    Ok(hex::encode(hasher.finish().0))
}
