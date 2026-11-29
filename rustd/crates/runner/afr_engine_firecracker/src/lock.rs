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
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: Held(file) }),
            Err(TryLockError::WouldBlock) => Err(state_held(lock)),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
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
        match file.try_lock() {
            Ok(()) => Ok(Self {
                _file: Held(file),
                image: image.to_owned(),
            }),
            Err(TryLockError::WouldBlock) => Err(image_held(image.to_owned())),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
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

    use std::fs;
    use std::io::{self, PipeWriter, Read as _, Write as _};
    use std::os::unix::process::CommandExt as _;
    use std::process::{Child, Command};
    use std::thread::{self, JoinHandle};

    use super::ImageLock;

    /// A program that exits at once.
    const EXITS: &str = "/usr/bin/true";

    /// A child stopped between its fork and its exec, where it has every
    /// descriptor its parent had open at the fork. A byte written to the pipe
    /// lets it exec, and the handle then joins to the started child.
    fn forked_before_exec() -> (PipeWriter, JoinHandle<io::Result<Child>>) {
        let (mut reached, at_fork) = io::pipe().unwrap();
        let (wait, go) = io::pipe().unwrap();
        let mut command = Command::new(EXITS);
        let stop = move || {
            (&at_fork).write_all(&[0])?;
            (&wait).read_exact(&mut [0])
        };
        // SAFETY: the hook runs in the child between fork and exec, where only
        // async-signal-safe calls are sound. It makes one `write` and one
        // `read` on pipes opened before the fork, and allocates nothing.
        unsafe { command.pre_exec(stop) };
        // A spawn returns once its child execs, so this one waits on a thread
        // of its own.
        let spawning = thread::spawn(move || command.spawn());
        reached.read_exact(&mut [0]).unwrap();
        (go, spawning)
    }

    /// A process forked while a lock is held has the lock's descriptor until
    /// it execs. The lock is free all the same once its owner drops it, so
    /// the next take passes while such a child still stands before its exec.
    #[test]
    fn test_a_dropped_lock_is_free_while_a_forked_child_still_has_its_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("workspace.img");
        fs::write(&image, b"").unwrap();
        let held = ImageLock::take(&image).unwrap();
        let (mut go, spawning) = forked_before_exec();

        drop(held);
        let retaken = ImageLock::take(&image).map_err(|refused| refused.detail());

        go.write_all(&[0]).unwrap();
        let exited = spawning.join().unwrap().unwrap().wait().unwrap();
        assert_eq!(retaken.as_ref().map(ImageLock::image), Ok(image.as_path()));
        assert!(exited.success(), "the child ran on to its exec: {exited}");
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
