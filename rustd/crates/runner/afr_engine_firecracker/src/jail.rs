//! One microVM's jail: its own user and group, the directory that holds it,
//! the chroot the stock jailer starts its monitor in, and the jailer's
//! command line.
//!
//! ```text
//!   <state>/<id>/                  0700 root   kept across a Stop park
//!     workspace.img                0600 jail   the guest's data drive, locked while it runs
//!     netns                        0600 root   the bound namespace the jailer joins
//!     jail/firecracker/<id>/root/  0700 jail   rebuilt every boot
//!       vmlinux initrd config.json names       0600 jail
//!       toolbox                    0600 jail   block node of the verified loop device
//!       workspace.img              the image, hard-linked
//!       v.sock                     the monitor's vsock socket, made by it
//! ```
//!
//! Every file in a jail is its user's alone, so a monitor cannot open another
//! jail's image, socket or chroot.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use af_core::limits::MAX_WORKERS;
use afr_engine::Result;
use rustix::fs::{FileType, Gid, Mode, Uid};

use crate::config::Binaries;
use crate::error::jails_held;
use crate::machine::{CONFIG, INITRD, KERNEL, NAMES, TOOLBOX, VSOCK, WORKSPACE};

/// The workspace image's name in its sandbox's directory.
pub(crate) const IMAGE_FILE: &str = "workspace.img";
/// The bound namespace's name in its sandbox's directory.
pub(crate) const NAMESPACE_FILE: &str = "netns";
/// Where the jailer makes its chroots, in a sandbox's directory.
const JAIL_DIR: &str = "jail";
/// The chroot's own directory name, below the jailer's `<exec>/<id>/`.
const ROOT_DIR: &str = "root";
/// A jail's directories and files: its user's alone.
pub(crate) const DIR_MODE: u32 = 0o700;
pub(crate) const FILE_MODE: u32 = 0o600;
/// Read-only artifacts inside a jail chroot (kernel, initrd, config, names, toolbox).
const READ_ONLY_MODE: u32 = 0o400;
/// Minimum `RLIMIT_FSIZE` headroom above the workspace disk image (16 MiB).
const FSIZE_HEADROOM_BYTES: u64 = 16 * 1024 * 1024;
/// Minimum `RLIMIT_FSIZE` bound (64 MiB) for small workspace images.
const FSIZE_MIN_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum open file descriptors permitted to one Firecracker VMM process.
const NO_FILE_LIMIT: u32 = 1024;
/// The sector a drive is read in: virtio-blk counts a drive in 512-byte
/// sectors, so a names drive is padded to a whole one or its tail is unread.
const SECTOR_BYTES: usize = 512;

/// The jail users and groups this host hands out: one per running microVM,
/// as many as a runner runs workers.
#[derive(Debug)]
pub(crate) struct JailIds {
    first: u32,
    /// The offsets from `first` that a running microVM holds.
    held: Mutex<BTreeSet<u32>>,
}

impl JailIds {
    /// The range starting at `first`.
    pub(crate) fn new(first: u32) -> Arc<Self> {
        Arc::new(Self {
            first,
            held: Mutex::new(BTreeSet::new()),
        })
    }

    /// The lowest id no running microVM holds, held until dropped.
    pub(crate) fn claim(self: &Arc<Self>) -> Result<JailId> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let offset = (0..MAX_WORKERS)
            .find(|offset| !held.contains(offset))
            .ok_or_else(|| jails_held(MAX_WORKERS))?;
        let id = self
            .first
            .checked_add(offset)
            .ok_or_else(|| jails_held(MAX_WORKERS))?;
        held.insert(offset);
        Ok(JailId {
            ids: Arc::clone(self),
            offset,
            id,
            abandoned: false,
        })
    }
}

/// One jail user and group, released when dropped unless abandoned.
#[derive(Debug)]
pub(crate) struct JailId {
    ids: Arc<JailIds>,
    offset: u32,
    id: u32,
    abandoned: bool,
}

impl JailId {
    /// The user and group a monitor in this jail runs as and owns its files as.
    pub(crate) const fn owner(&self) -> (u32, u32) {
        (self.id, self.id)
    }

    /// Keeps this UID/GID held for the life of the process (used if a monitor
    /// could not be confirmed exited on drop, preventing cross-tenant UID reuse).
    pub(crate) fn abandon(mut self) {
        self.abandoned = true;
    }
}

impl Drop for JailId {
    fn drop(&mut self) {
        if self.abandoned {
            return;
        }
        let mut held = self.ids.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.remove(&self.offset);
    }
}

/// Where one sandbox's pieces live.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    dir: PathBuf,
    root: PathBuf,
}

impl Layout {
    /// The layout of sandbox `id` under `state_dir`, its monitor `firecracker`.
    pub(crate) fn new(state_dir: &Path, id: &str, firecracker: &Path) -> Self {
        let dir = state_dir.join(id);
        let exec = firecracker.file_name().unwrap_or_default();
        let root = dir.join(JAIL_DIR).join(exec).join(id).join(ROOT_DIR);
        Self { dir, root }
    }

    /// The sandbox's directory.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Its workspace image.
    pub(crate) fn image(&self) -> PathBuf {
        self.dir.join(IMAGE_FILE)
    }

    /// Where its namespace is bound.
    pub(crate) fn namespace(&self) -> PathBuf {
        self.dir.join(NAMESPACE_FILE)
    }

    /// The jail's chroot, and the monitor's vsock socket's name beneath it:
    /// the host reaches the socket by that name inside that directory, never
    /// by a path a monitor could redirect.
    pub(crate) fn socket(&self) -> (&Path, &'static str) {
        (&self.root, VSOCK.trim_start_matches('/'))
    }

    /// Where `path`, as the monitor names it, sits on the host.
    fn in_jail(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }

    /// Removes the chroot a boot used; the image and the directory stay.
    pub(crate) fn clear_jail(&self) -> io::Result<()> {
        match fs::remove_dir_all(self.dir.join(JAIL_DIR)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _cleared => Ok(()),
        }
    }
}

/// What one boot's chroot holds besides the image.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Furnishing<'a> {
    pub(crate) binaries: &'a Binaries,
    /// The toolbox's loop device, `major:minor`.
    pub(crate) toolbox: (u32, u32),
    pub(crate) config: &'a str,
    /// The names drive's text, when the plan has one.
    pub(crate) names: Option<&'a str>,
}

/// Builds a fresh chroot for one boot, every file `owner`'s alone.
///
/// # Errors
/// A file cannot be made, copied, linked or given its owner.
pub(crate) fn furnish(layout: &Layout, owner: (u32, u32), with: Furnishing<'_>) -> Result<()> {
    layout.clear_jail()?;
    DirBuilder::new()
        .recursive(true)
        .mode(DIR_MODE)
        .create(&layout.root)?;
    own(&layout.root, owner, DIR_MODE)?;
    for (from, to) in [
        (&with.binaries.kernel, KERNEL),
        (&with.binaries.initrd, INITRD),
    ] {
        let copy = layout.in_jail(to);
        fs::copy(from, &copy)?;
        own(&copy, owner, READ_ONLY_MODE)?;
    }
    let toolbox = layout.in_jail(TOOLBOX);
    let (major, minor) = with.toolbox;
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &toolbox,
        FileType::BlockDevice,
        Mode::from_raw_mode(READ_ONLY_MODE),
        rustix::fs::makedev(major, minor),
    )
    .map_err(io::Error::from)?;
    own(&toolbox, owner, READ_ONLY_MODE)?;
    fs::hard_link(layout.image(), layout.in_jail(WORKSPACE))?;
    write_owned_mode(
        &layout.in_jail(CONFIG),
        with.config.as_bytes(),
        owner,
        READ_ONLY_MODE,
    )?;
    if let Some(names) = with.names {
        let mut sectors = names.as_bytes().to_vec();
        sectors.resize(
            sectors.len().div_ceil(SECTOR_BYTES).max(1) * SECTOR_BYTES,
            0,
        );
        write_owned_mode(&layout.in_jail(NAMES), &sectors, owner, READ_ONLY_MODE)?;
    }
    Ok(())
}

/// Gives `path` to `owner` with `mode`, whatever the umask made it.
pub(crate) fn own(path: &Path, (uid, gid): (u32, u32), mode: u32) -> io::Result<()> {
    rustix::fs::chown(path, Some(Uid::from_raw(uid)), Some(Gid::from_raw(gid)))?;
    fs::set_permissions(path, Permissions::from_mode(mode))
}

/// Writes `bytes` to a new file at `path`, owned by `owner` with `mode`.
fn write_owned_mode(path: &Path, bytes: &[u8], owner: (u32, u32), mode: u32) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(path)?
        .write_all(bytes)?;
    own(path, owner, mode)
}

/// The jailer's command line for sandbox `id`: its monitor, as `owner`, in
/// the chroot `layout` names and the namespace bound there, started from its
/// configuration file with no API socket and bounded file-size / FD rlimits.
pub(crate) fn jailer_arguments(
    layout: &Layout,
    id: &str,
    owner: (u32, u32),
    binaries: &Binaries,
    disk_bytes: u64,
) -> Vec<OsString> {
    let (uid, gid) = owner;
    let fsize = disk_bytes
        .saturating_add(FSIZE_HEADROOM_BYTES)
        .max(FSIZE_MIN_BYTES);
    vec![
        "--id".into(),
        id.into(),
        "--exec-file".into(),
        binaries.firecracker.clone().into(),
        "--uid".into(),
        uid.to_string().into(),
        "--gid".into(),
        gid.to_string().into(),
        "--chroot-base-dir".into(),
        layout.dir.join(JAIL_DIR).into(),
        "--netns".into(),
        layout.namespace().into(),
        "--resource-limit".into(),
        format!("fsize={fsize}").into(),
        "--resource-limit".into(),
        format!("no-file={NO_FILE_LIMIT}").into(),
        "--".into(),
        "--config-file".into(),
        CONFIG.into(),
        "--no-api".into(),
    ]
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
    )]

    use af_core::limits::MAX_WORKERS;

    use super::JailIds;

    /// The first jail user the range starts at.
    const FIRST: u32 = 100_000;

    /// Each running microVM holds one jail user, the lowest free one; with
    /// every user held the next claim is refused naming how many there are,
    /// and a user freed by its microVM ending is the next one handed out.
    #[test]
    fn test_the_lowest_free_jail_user_is_handed_out_until_every_one_is_held() {
        let ids = JailIds::new(FIRST);

        let mut held: Vec<_> = (0..MAX_WORKERS).map(|_| ids.claim().unwrap()).collect();
        let refused = ids.claim().unwrap_err();
        drop(held.remove(5));
        let again = ids.claim().unwrap();

        assert_eq!(held.first().unwrap().owner(), (100_000, 100_000));
        assert_eq!(held.last().unwrap().owner(), (100_063, 100_063));
        assert_eq!(
            refused.detail(),
            "every one of the 64 jail users of this host is held by a microVM"
        );
        assert_eq!(again.owner(), (100_005, 100_005));
    }
}
