//! One microVM per workspace image: an exclusive lock taken on the image
//! before its drive is attached and held while its monitor runs, so a second
//! attach is refused before a second monitor starts.
//!
//! Two monitors writing one ext4 image corrupt it — the guest reads
//! `checksum invalid` — and Firecracker takes no lock of its own. The lock is
//! the kernel's `flock` on the image's inode, so the hard link in a jail is
//! the same lock, and a runner that dies drops it with its descriptor.
//!
//! One engine per state directory, the same way: [`StateLock`] is taken
//! before the engine's boot sweep, which removes every sandbox directory it
//! finds, so a second runner started over a serving one's directory is
//! refused instead of removing its live microVMs.
//!
//! A drop unlocks, then closes. The kernel keeps a lock on the open file for
//! as long as any descriptor of it stays open, and a process the runner forks
//! has every one of the runner's descriptors until it execs. Left to the
//! close, a dropped lock would stay held for that moment, and a take made in
//! it would be refused for a lock nobody owns.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use afr_engine::Result;

use crate::error::image_held;
#[cfg(target_os = "linux")]
use crate::error::state_held;

/// The lock file's name in a state directory: no sandbox identifier, so no
/// sweep reads it as a sandbox.
#[cfg(target_os = "linux")]
const STATE_LOCK_FILE: &str = "engine.lock";

/// A locked file, unlocked when dropped: its close alone would leave the
/// lock with any forked process that has not yet reached its exec.
#[derive(Debug)]
struct Held(File);

impl Held {
    /// `file` as `attempt` left it: locked, or refused as `held` says when
    /// another holder has it, or the file system's own error.
    fn judged(
        attempt: Result<(), TryLockError>,
        file: File,
        held: impl FnOnce() -> afr_engine::Error,
    ) -> Result<Self> {
        match attempt {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(held()),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // The close that follows releases it whatever this answers.
        drop(self.0.unlock());
    }
}

/// The exclusive lock on one state directory, released when dropped.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(crate) struct StateLock {
    /// Kept open: the lock lives until this is dropped.
    _file: Held,
}

#[cfg(target_os = "linux")]
impl StateLock {
    /// Takes the lock on `state_dir`, made when absent, without waiting.
    ///
    /// # Errors
    /// Another engine holds it, which is refused naming the lock file, or
    /// the directory or the file cannot be made.
    pub(crate) fn take(state_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(state_dir)?;
        let lock = state_dir.join(STATE_LOCK_FILE);
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock)?;
        let held = Held::judged(file.try_lock(), file, || state_held(lock))?;
        Ok(Self { _file: held })
    }
}

/// The exclusive lock on one workspace image, released when dropped.
#[derive(Debug)]
pub struct ImageLock {
    /// Kept open: the lock lives until this is dropped.
    _file: Held,
    image: PathBuf,
}

impl ImageLock {
    /// Takes the lock on `image` without waiting.
    ///
    /// # Errors
    /// Another holder has it, which is refused naming the image, or the image
    /// cannot be opened.
    pub fn take(image: &Path) -> Result<Self> {
        let file = File::options().read(true).write(true).open(image)?;
        let held = Held::judged(file.try_lock(), file, || image_held(image.to_owned()))?;
        Ok(Self {
            _file: held,
            image: image.to_owned(),
        })
    }

    /// The image it holds.
    #[must_use]
    pub fn image(&self) -> &Path {
        &self.image
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
    )]

    use std::fs::{self, File, TryLockError};
    use std::io;
    use std::process::{Command, Stdio};

    use super::{Held, ImageLock};
    use crate::error::image_held;

    /// A process the runner starts while a lock is held has the lock's open
    /// file until it ends, as a forked one has it until its exec. The lock is
    /// free all the same once its owner drops it, so the next take passes
    /// while such a child still runs.
    #[test]
    #[expect(
        clippy::used_underscore_binding,
        reason = "the child is given the lock's own open file, which only the lock holds"
    )]
    fn test_a_dropped_lock_is_free_while_a_child_still_has_its_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("workspace.img");
        fs::write(&image, b"").unwrap();
        let held = ImageLock::take(&image).unwrap();
        let shared = held._file.0.try_clone().unwrap();
        let mut child = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::from(shared))
            .spawn()
            .unwrap();

        drop(held);
        let retaken = ImageLock::take(&image).map_err(|refused| refused.detail());

        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(retaken.as_ref().map(ImageLock::image), Ok(image.as_path()));
    }

    /// A lock another holder has is the refusal that names the image; one the
    /// file system will not take at all answers with its own error instead.
    #[test]
    fn test_a_busy_lock_is_the_refusal_and_an_unlockable_file_is_its_own_error() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("workspace.img");
        let (busy, unlockable) = (File::create(&image).unwrap(), File::create(&image).unwrap());
        let held = || image_held(image.clone());

        let refused = Held::judged(Err(TryLockError::WouldBlock), busy, held).unwrap_err();
        let failed = Held::judged(
            Err(TryLockError::Error(io::Error::from(
                io::ErrorKind::Unsupported,
            ))),
            unlockable,
            held,
        )
        .unwrap_err();

        assert!(
            refused.detail().contains("is locked by a running microVM"),
            "{}",
            refused.detail()
        );
        assert_eq!(failed.detail(), "an input/output call failed");
        let cause = std::error::Error::source(&failed)
            .and_then(|source| source.downcast_ref::<io::Error>())
            .map(io::Error::kind);
        assert_eq!(cause, Some(io::ErrorKind::Unsupported));
    }

    #[test]
    fn test_a_second_attach_of_a_held_workspace_image_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("workspace.img");
        fs::write(&image, b"").unwrap();
        let linked = dir.path().join("linked.img");
        fs::hard_link(&image, &linked).unwrap();

        let held = ImageLock::take(&image).unwrap();
        let refused = ImageLock::take(&linked).unwrap_err();

        let reason = refused.detail();
        assert!(
            reason.contains("is locked by a running microVM"),
            "{reason}"
        );
        assert!(reason.contains("linked.img"), "{reason}");
        assert_eq!(held.image(), image);
        drop(held);
        let retaken = ImageLock::take(&linked).unwrap();
        assert_eq!(retaken.image(), linked);
    }
}
