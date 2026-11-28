//! The guest's two writable drives: the workspace, which a save holds and a
//! restore puts another generation in place of, and the scratch space
//! beside it, which no save holds.
//!
//! ```text
//!   vdb  ext4 at /disk     its workspace/ bound at /workspace
//!   vdc  ext4 at /scratch  its tmp/ bound at /tmp, world-writable and sticky
//!   detach   the record of what is touched let go ─► /workspace and /disk
//!            unmounted: the host may then rewind vdb
//!   attach   vdb mounted and bound again ─► what is touched recorded again
//! ```
//!
//! Each drive is the size of the run's disk limit, so a full workspace
//! leaves `/tmp` its room and a full `/tmp` the workspace its own. A drive
//! unmounts only once nothing holds a file on it: the guest agent closes its
//! own handle and ends every tenant process before it asks.

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::Path;
use std::sync::Arc;

use af_guest_wire::{GUEST_USER, WORKSPACE_ROOT};
use afg_confine::WorkspaceDisk;
use rustix::fs::{Gid, Uid};
use rustix::mount::{MountFlags, UnmountFlags, mount, mount_bind, unmount};

use super::tracker::Tracking;

/// Where the workspace's drive is mounted, and the workspace's tree on it.
pub(super) const DISK: &str = "/disk";
pub(super) const DISK_WORKSPACE: &str = "workspace";

/// One writable drive: where it is mounted, and the tree of it bound where
/// tenant code reaches it, with the mode that tree is made with.
struct Drive {
    device: &'static str,
    at: &'static str,
    tree: &'static str,
    bound: &'static str,
    mode: u32,
}

/// The workspace's drive, the second the guest kernel is given.
const WORKSPACE: Drive = Drive {
    device: "/dev/vdb",
    at: DISK,
    tree: DISK_WORKSPACE,
    bound: WORKSPACE_ROOT,
    mode: 0o755,
};

/// The scratch drive, the third.
const SCRATCH: Drive = Drive {
    device: "/dev/vdc",
    at: "/scratch",
    tree: "tmp",
    bound: "/tmp",
    mode: 0o1777,
};

impl Drive {
    /// Mounts the drive and binds its tree, made the guest user's when the
    /// drive is fresh.
    fn mount(&self) -> io::Result<()> {
        fs::create_dir_all(self.at)?;
        let quiet = MountFlags::NOSUID | MountFlags::NODEV;
        mount(self.device, self.at, "ext4", quiet, None)?;
        let on_disk = Path::new(self.at).join(self.tree);
        if !on_disk.exists() {
            DirBuilder::new().mode(self.mode).create(&on_disk)?;
            fs::set_permissions(&on_disk, Permissions::from_mode(self.mode))?;
            let (uid, gid) = GUEST_USER;
            rustix::fs::chown(&on_disk, Some(Uid::from_raw(uid)), Some(Gid::from_raw(gid)))?;
        }
        fs::create_dir_all(self.bound)?;
        Ok(mount_bind(&on_disk, self.bound)?)
    }

    /// Unmounts the tree and then the drive; a drive that stays is bound
    /// again, so it is mounted as it was.
    fn unmount(&self) -> io::Result<()> {
        unmount(self.bound, UnmountFlags::empty())?;
        unmount(self.at, UnmountFlags::empty()).map_err(|busy| {
            let on_disk = Path::new(self.at).join(self.tree);
            let _bound_again = mount_bind(&on_disk, self.bound);
            busy.into()
        })
    }
}

/// Mounts both writable drives where the guest serves them from.
pub(super) fn mount_drives() -> io::Result<()> {
    WORKSPACE.mount()?;
    SCRATCH.mount()
}

/// The workspace's drive as the inner environment takes it away and brings
/// it back: the record of what is touched on it holds a file on the drive,
/// so it goes before the unmount and comes back after the mount.
#[derive(Debug)]
pub(super) struct Workspace {
    tracker: Arc<Tracking>,
}

impl Workspace {
    /// The workspace's drive, whose touches `tracker` records.
    pub(super) const fn tracked_by(tracker: Arc<Tracking>) -> Self {
        Self { tracker }
    }
}

impl WorkspaceDisk for Workspace {
    fn unmount(&self) -> io::Result<()> {
        self.tracker.release();
        WORKSPACE
            .unmount()
            .inspect_err(|_stayed| self.tracker.rearm())
    }

    fn mount(&self) -> io::Result<()> {
        WORKSPACE.mount()?;
        self.tracker.rearm();
        Ok(())
    }
}
