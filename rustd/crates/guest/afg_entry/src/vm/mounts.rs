//! Guest VM filesystem mounts and `/dev/vdc` names-drive binding.

use std::ffi::CString;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, Read as _};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _, symlink};
use std::path::Path;

use af_cgroup::CGROUP_ROOT;
use af_guest_wire::{GUEST_USER, GuestEntry, WORKSPACE_ROOT};
use rustix::fs::{Gid, Uid};
use rustix::mount::{MountFlags, mount, mount_bind};

use super::run;
use crate::confine::DEV_SHM;
use crate::error::Result;

/// The drives, as the guest kernel names them in the order they are attached.
const TOOLBOX_DRIVE: &str = "/dev/vda";
const WORKSPACE_DRIVE: &str = "/dev/vdb";
const NAMES_DRIVE: &str = "/dev/vdc";
/// Where each drive is mounted.
const TOOLBOX: &str = "/toolbox";
pub(super) const DISK: &str = "/disk";
/// The workspace's tree on the disk.
pub(super) const DISK_WORKSPACE: &str = "workspace";
/// The toolbox's trees the guest takes as its own, and the merged-`/usr`
/// links Debian keeps beside them.
const TOOLBOX_TREES: [&str; 2] = ["usr", "etc"];
const USR_LINKS: [(&str, &str); 4] = [
    ("/bin", "usr/bin"),
    ("/sbin", "usr/sbin"),
    ("/lib", "usr/lib"),
    ("/lib64", "usr/lib64"),
];
/// The disk's two trees, each with the mode it is bound with: the workspace,
/// and the scratch space beside it that shares the disk's limit.
const DISK_TREES: [(&str, &str, u32); 2] = [
    (DISK_WORKSPACE, WORKSPACE_ROOT, 0o755),
    ("tmp", "/tmp", 0o1777),
];
/// Where the names drive's files are written, and where each is bound: a
/// re-plan's hosts file is staged in the same directory.
pub(super) const RUN: &str = "/run";
pub(super) const HOSTS: &str = "/etc/hosts";
const NAMED: [(&str, &str); 2] = [
    ("/run/hosts", HOSTS),
    ("/run/resolv.conf", "/etc/resolv.conf"),
];
/// Maximum bytes read from the `/dev/vdc` names drive (1 MiB).
const MAX_NAMES_DRIVE_BYTES: u64 = 1024 * 1024;
/// Path of the vsock device node restricted to root only inside the guest.
const VSOCK_DEVICE: &str = "/dev/vsock";

/// One file system the guest mounts at boot.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Mount {
    pub(super) source: &'static str,
    pub(super) target: &'static str,
    pub(super) kind: &'static str,
    pub(super) flags: MountFlags,
    /// The options the kernel's `mount` takes beside the flags.
    pub(super) data: Option<String>,
}

/// Every file system the guest serves from, in the order they are mounted:
/// `/dev` before the `devpts` and `tmpfs` it holds, and the cgroup tree under
/// `/sys`.
pub(super) fn mounts(shared_memory_bytes: u64) -> [Mount; 8] {
    let quiet = MountFlags::NOSUID | MountFlags::NODEV;
    let of = |source, target, kind, flags, data| Mount {
        source,
        target,
        kind,
        flags,
        data,
    };
    [
        of("proc", "/proc", "proc", quiet | MountFlags::NOEXEC, None),
        of("sysfs", "/sys", "sysfs", quiet | MountFlags::NOEXEC, None),
        of(
            "cgroup2",
            CGROUP_ROOT,
            "cgroup2",
            quiet | MountFlags::NOEXEC,
            None,
        ),
        of(
            "devtmpfs",
            "/dev",
            "devtmpfs",
            MountFlags::NOSUID | MountFlags::NOEXEC,
            None,
        ),
        of(
            "devpts",
            "/dev/pts",
            "devpts",
            quiet | MountFlags::NOEXEC,
            None,
        ),
        of(
            TOOLBOX_DRIVE,
            TOOLBOX,
            "erofs",
            MountFlags::RDONLY | MountFlags::NODEV | MountFlags::NOSUID,
            None,
        ),
        of(WORKSPACE_DRIVE, DISK, "ext4", quiet, None),
        of(
            "tmpfs",
            DEV_SHM,
            "tmpfs",
            quiet | MountFlags::NOEXEC,
            Some(format!("size={shared_memory_bytes},mode=1777")),
        ),
    ]
}

/// Mounts every file system the guest serves from.
pub(super) fn mount_all(entry: GuestEntry) -> Result<()> {
    for Mount {
        source,
        target,
        kind,
        flags,
        data,
    } in mounts(entry.shared_memory_bytes)
    {
        fs::create_dir_all(target)?;
        let data = data
            .map(CString::new)
            .transpose()
            .map_err(io::Error::other)?;
        mount(source, target, kind, flags, data.as_deref()).map_err(io::Error::from)?;
    }
    run::mount_run(Path::new(RUN))?;
    if let Err(error) = fs::set_permissions(VSOCK_DEVICE, Permissions::from_mode(0o600))
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    for tree in TOOLBOX_TREES {
        let target = Path::new("/").join(tree);
        fs::create_dir_all(&target)?;
        mount_bind(Path::new(TOOLBOX).join(tree), &target).map_err(io::Error::from)?;
    }
    for (link, to) in USR_LINKS {
        if !Path::new(link).exists() {
            symlink(to, link)?;
        }
    }
    for (tree, target, mode) in DISK_TREES {
        let on_disk = Path::new(DISK).join(tree);
        if !on_disk.exists() {
            DirBuilder::new().mode(mode).create(&on_disk)?;
            fs::set_permissions(&on_disk, Permissions::from_mode(mode))?;
            let (uid, gid) = GUEST_USER;
            rustix::fs::chown(&on_disk, Some(Uid::from_raw(uid)), Some(Gid::from_raw(gid)))
                .map_err(io::Error::from)?;
        }
        fs::create_dir_all(target)?;
        mount_bind(&on_disk, target).map_err(io::Error::from)?;
    }
    bind_names(
        Path::new(NAMES_DRIVE),
        NAMED.map(|(written, bound)| (Path::new(written), Path::new(bound))),
    )
}

/// Binds the names drive's hosts and resolver files over the toolbox's, when
/// the plan attached one: a hosts file, a NUL, a resolver file, then padding.
/// Each is written to the first path of its pair and bound over the second,
/// where one exists.
pub(super) fn bind_names(drive: &Path, named: [(&Path, &Path); 2]) -> Result<()> {
    if !drive.exists() {
        return Ok(());
    }
    let mut bytes = Vec::new();
    File::open(drive)?
        .take(MAX_NAMES_DRIVE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_NAMES_DRIVE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "names drive exceeds 1 MiB limit",
        )
        .into());
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut files = text.trim_end_matches('\0').splitn(2, '\0');
    for (written, bound) in named {
        fs::write(written, files.next().unwrap_or_default())?;
        if bound.exists() {
            mount_bind(written, bound).map_err(io::Error::from)?;
        }
    }
    Ok(())
}
