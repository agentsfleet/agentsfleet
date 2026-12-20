//! Which toolbox images a host keeps: the current and previous releases, and
//! any image a run or warm slot still holds.
//!
//! A sandbox holds the toolbox it runs on by keeping a clone of its `Arc`, so
//! a hold is a strong count, and an image whose only `Arc` is this registry's
//! is held by nothing. Retention runs at every verification; an image held past
//! its release goes at the first one after its last sandbox does.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use af_core::error_code::{Coded as _, Logged};

use super::{Manifest, Toolbox, stage};
use crate::error::{Result, ToolboxRefusal};

/// How many of the newest releases a host keeps mounted whether or not a
/// sandbox holds them: the current one, and the previous one to roll back to.
pub const TOOLBOX_KEEP_RELEASES: usize = 2;
/// The event an image retention let go of is logged under.
const EVENT_RELEASED: &str = "sandbox_toolbox_released";
/// The event an image retention could not let go of is logged under.
const EVENT_RELEASE_FAILED: &str = "sandbox_toolbox_release_failed";
/// The event a published image staged again is logged under.
const EVENT_RESTAGED: &str = "sandbox_toolbox_restaged";
/// The event a published image no verified release names is removed under.
const EVENT_PRUNED: &str = "sandbox_toolbox_pruned";
/// The event an image still mounted when its host stops is logged under.
const EVENT_UNMOUNT_FAILED: &str = "sandbox_toolbox_unmount_failed";
/// The refusals that say the published file is not the manifest's image, so
/// a fresh copy of the download may be.
const REFUSALS_OF_THE_FILE: [ToolboxRefusal; 3] = [
    ToolboxRefusal::Length,
    ToolboxRefusal::Digest,
    ToolboxRefusal::NotAFile,
];

/// Mounts an verified image and unmounts one: the kernel on a host, a
/// recorder in the unit suites.
pub trait Mounter: fmt::Debug + Send + Sync {
    /// Mounts `image`, the published file `manifest` names.
    ///
    /// # Errors
    /// The image is not the manifest's, or the mount is refused.
    fn mount(&self, manifest: &Manifest, image: &Path) -> Result<Toolbox>;

    /// Unmounts `toolbox`, which no sandbox holds.
    ///
    /// # Errors
    /// The kernel refuses the unmount.
    fn unmount(&self, toolbox: &Toolbox) -> Result<()>;
}

/// The images one host has verified, oldest first, under one directory.
#[derive(Debug)]
pub struct Toolboxes<M> {
    dir: PathBuf,
    mounter: M,
    verified: Mutex<Vec<Arc<Toolbox>>>,
}

impl<M: Mounter> Toolboxes<M> {
    /// The images under `dir`, after sweeping what an interrupted runner left
    /// in staging.
    ///
    /// # Errors
    /// The staging directory cannot be read or a partial file removed.
    pub fn open(dir: PathBuf, mounter: M) -> Result<Self> {
        stage::sweep(&dir)?;
        Ok(Self {
            dir,
            mounter,
            verified: Mutex::new(Vec::new()),
        })
    }

    /// Verifies the image `manifest` names as the current release, staging it
    /// from `source` first when it is not yet published, then lets go of what
    /// retention no longer keeps. An old image retention cannot let go of is
    /// logged and stays verified for the next pass: it does not refuse the new
    /// release. Blocks: it reads the whole image.
    ///
    /// # Errors
    /// The image cannot be staged or verified; the releases already verified
    /// stay as they were.
    pub fn verify(&self, manifest: &Manifest, source: &Path) -> Result<Arc<Toolbox>> {
        let image = stage::published(&self.dir, manifest);
        let fresh = !image.exists();
        if fresh {
            stage::stage(manifest, source, &self.dir)?;
        }
        let mut verified = self.verified();
        let existing = verified
            .iter()
            .position(|toolbox| toolbox.digest() == manifest.sha256());
        let toolbox = match existing {
            Some(index) => verified.remove(index),
            None => Arc::new(self.mount(manifest, source, &image, fresh)?),
        };
        verified.push(Arc::clone(&toolbox));
        let retained = self.retain_in(&mut verified);
        let pruned = self.prune(&verified);
        let kept = retained.and(pruned);
        drop(verified);
        if let Err(stuck) = kept {
            let Logged { error_code, reason } = stuck.logged();
            let event = EVENT_RELEASE_FAILED;
            tracing::warn!(error_code, reason, event);
        }
        Ok(toolbox)
    }

    /// The digests verified, oldest first.
    #[must_use]
    pub fn digests(&self) -> Vec<String> {
        self.verified()
            .iter()
            .map(|toolbox| toolbox.digest().to_owned())
            .collect()
    }

    /// Unmounts every verified image and keeps its published file: the next
    /// start of the same release mounts that file in place, its digest checked
    /// again, rather than copying the download a second time. A file no
    /// verified release names goes at the next verification.
    ///
    /// # Errors
    /// An unmount was refused; the images not yet unmounted stay verified.
    pub fn close(&self) -> Result<()> {
        let mut verified = self.verified();
        let mut stayed = Vec::new();
        let mut first_error = None;
        while let Some(toolbox) = verified.pop() {
            if let Err(refused) = self.mounter.unmount(&toolbox) {
                stayed.push(toolbox);
                if first_error.is_none() {
                    first_error = Some(refused);
                }
            }
        }
        stayed.reverse();
        *verified = stayed;
        drop(verified);
        first_error.map_or(Ok(()), Err)
    }

    /// Mounts the published `image`. One published before this verification
    /// that is no longer the manifest's image, rotted, edited in place or
    /// swapped for a link, is removed and staged again from `source`, once.
    fn mount(
        &self,
        manifest: &Manifest,
        source: &Path,
        image: &Path,
        fresh: bool,
    ) -> Result<Toolbox> {
        match self.mounter.mount(manifest, image) {
            Err(refused)
                if !fresh
                    && refused
                        .toolbox_refusal()
                        .is_some_and(|refusal| REFUSALS_OF_THE_FILE.contains(&refusal)) =>
            {
                let digest = manifest.sha256();
                let Logged { error_code, reason } = refused.logged();
                let event = EVENT_RESTAGED;
                tracing::warn!(error_code, digest, reason, event);
                fs::remove_file(image)?;
                stage::stage(manifest, source, &self.dir)?;
                self.mounter.mount(manifest, image)
            }
            mounted => mounted,
        }
    }

    /// Unmounts and removes every image past the newest
    /// [`TOOLBOX_KEEP_RELEASES`] that no sandbox holds. One whose release is
    /// refused stays verified while the pass continues over remaining releases.
    fn retain_in(&self, verified: &mut Vec<Arc<Toolbox>>) -> Result<()> {
        let mut index = 0;
        let mut first_error = None;
        while index < verified.len().saturating_sub(TOOLBOX_KEEP_RELEASES) {
            let held = verified
                .get(index)
                .is_some_and(|toolbox| Arc::strong_count(toolbox) > 1);
            if held {
                index += 1;
                continue;
            }
            let toolbox = verified.remove(index);
            if let Err(refused) = self.release(&toolbox) {
                verified.insert(index, toolbox);
                index += 1;
                if first_error.is_none() {
                    first_error = Some(refused);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Removes `toolbox`'s published image, then unmounts it, so an image
    /// still on the list is always still mounted: one whose file will not go
    /// stays mounted, and one whose unmount is refused stays mounted with its
    /// file already gone, which the next pass takes in its stride.
    fn release(&self, toolbox: &Toolbox) -> Result<()> {
        let image = self.dir.join(super::image_name(toolbox.digest()));
        match fs::remove_file(&image) {
            Err(failed) if failed.kind() != io::ErrorKind::NotFound => return Err(failed.into()),
            _removed_or_already_gone => {}
        }
        self.mounter.unmount(toolbox)?;
        let digest = toolbox.digest();
        let event = EVENT_RELEASED;
        tracing::info!(digest, event);
        Ok(())
    }

    /// Removes every published image under the directory that `verified`
    /// does not name: one an earlier start kept for a release this one no
    /// longer verifies.
    fn prune(&self, verified: &[Arc<Toolbox>]) -> Result<()> {
        let kept: Vec<String> = verified
            .iter()
            .map(|toolbox| super::image_name(toolbox.digest()))
            .collect();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            // A name that is not UTF-8 is no image's.
            if let Some(image) = name.to_str()
                && super::is_image_name(image)
                && !entry.file_type()?.is_dir()
                && !kept.iter().any(|keep| keep == image)
            {
                fs::remove_file(entry.path())?;
                let event = EVENT_PRUNED;
                tracing::info!(image, event);
            }
        }
        Ok(())
    }

    /// The verified images, whoever last held the lock: the list stays whole
    /// even if a holder panicked, because every change to it is one push,
    /// remove or insert.
    fn verified(&self) -> MutexGuard<'_, Vec<Arc<Toolbox>>> {
        self.verified.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A host's verified images for the life of its engine.
///
/// They are unmounted when this drops, however that life ends. A refused
/// unmount is logged and left: the process is ending either way, and the next
/// start adopts or detaches what stayed.
#[derive(Debug)]
pub struct MountedToolboxes<M: Mounter>(Toolboxes<M>);

impl<M: Mounter> MountedToolboxes<M> {
    /// Unmounts every image now, keeping each published file, as
    /// [`Toolboxes::close`] does.
    ///
    /// # Errors
    /// An unmount was refused; dropping this tries the rest once more.
    pub fn close(self) -> Result<()> {
        self.0.close()
    }
}

impl<M: Mounter> From<Toolboxes<M>> for MountedToolboxes<M> {
    fn from(toolboxes: Toolboxes<M>) -> Self {
        Self(toolboxes)
    }
}

impl<M: Mounter> Drop for MountedToolboxes<M> {
    fn drop(&mut self) {
        if let Err(stayed) = self.0.close() {
            let Logged { error_code, reason } = stayed.logged();
            let event = EVENT_UNMOUNT_FAILED;
            tracing::warn!(error_code, reason, event, "a toolbox image stayed mounted");
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod unmount_tests;
