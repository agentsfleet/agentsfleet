//! The bounds every saved path and link is held to, and a tree on the host
//! read through directory descriptors that never traverse links. Every save
//! reads the workspace through its sandbox's quiesce, so the host read serves
//! tests alone; a restore lands through the sandbox's engine.

use crate::{Result, error};
#[cfg(test)]
use cap_std::fs::Dir;
#[cfg(test)]
use rustix::fs::{Mode, OFlags};
use std::path::{Component, Path};
#[cfg(test)]
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read as _, Seek as _, SeekFrom},
    os::unix::fs::MetadataExt as _,
};

pub(super) const CHUNK: u64 = 8 * 1024 * 1024;

/// [`CHUNK`] as a length: it fits a `usize` on every host a runner runs on.
pub(super) fn chunk_bytes() -> usize {
    usize::try_from(CHUNK).unwrap_or(usize::MAX)
}

/// Metadata pinned while the sandbox is frozen, verified again on the opened file.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Identity {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

#[cfg(test)]
impl Identity {
    pub(super) fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub(super) enum Entry {
    File {
        identity: Identity,
        executable: bool,
    },
    Directory,
    Symlink {
        target: String,
    },
}

/// An opened root is owned by the capture operation, never a tenant path string.
#[cfg(test)]
#[derive(Debug)]
pub(super) struct Workspace {
    root: Dir,
}

#[cfg(test)]
impl Workspace {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(std::io::Error::from)?;
        Ok(Self {
            root: Dir::from_std_file(File::from(fd)),
        })
    }

    /// Complete bounded inventory. Unsupported names and special files refuse capture.
    pub(super) fn inventory(
        &self,
        stop: &tokio_util::sync::CancellationToken,
    ) -> Result<BTreeMap<String, Entry>> {
        super::inventory::scan(self, stop)
    }

    pub(super) fn chunk(
        &self,
        path: &str,
        identity: &Identity,
        offset: u64,
    ) -> Result<zeroize::Zeroizing<Vec<u8>>> {
        valid_path(path)?;
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut file = regular(&self.directory(parent)?, name)?;
        if Identity::of(&file.metadata()?) != *identity || offset > identity.size {
            return Err(error::config("checkpoint file changed after inventory"));
        }
        let length = (identity.size - offset).min(CHUNK);
        let mut bytes = zeroize::Zeroizing::new(vec![
            0;
            usize::try_from(length).map_err(|source| {
                error::boundary("checkpoint chunk size overflow", source)
            })?
        ]);
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut bytes)?;
        if Identity::of(&file.metadata()?) != *identity {
            return Err(error::config("checkpoint file changed during capture"));
        }
        Ok(bytes)
    }

    pub(super) fn directory(&self, path: &str) -> Result<Dir> {
        let mut directory = self.root.try_clone()?;
        if path.is_empty() {
            return Ok(directory);
        }
        valid_path(path)?;
        for part in path.split('/') {
            let fd = rustix::fs::openat(
                &directory,
                part,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(std::io::Error::from)?;
            directory = Dir::from_std_file(File::from(fd));
        }
        Ok(directory)
    }
}

#[cfg(test)]
pub(super) const fn size(entry: &Entry) -> u64 {
    match entry {
        Entry::File { identity, .. } => identity.size,
        Entry::Directory | Entry::Symlink { .. } => 0,
    }
}

#[cfg(test)]
pub(super) fn regular(directory: &Dir, name: &str) -> Result<File> {
    let fd = rustix::fs::openat(
        directory,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)?;
    let file = File::from(fd);
    if !file.metadata()?.is_file() {
        return Err(error::config("checkpoint content is not a regular file"));
    }
    Ok(file)
}

pub(super) fn valid_path_text(value: &str) -> Result<()> {
    garde::Validate::validate(&PathText { value })?;
    Ok(())
}

pub(super) fn valid_path(path: &str) -> Result<()> {
    valid_path_text(path)?;
    if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(error::config("checkpoint path is not a safe relative path"));
    }
    Ok(())
}

pub(super) fn valid_link(path: &str, target: &str) -> Result<()> {
    valid_path_text(target)?;
    let mut depth = path.split('/').count() - 1;
    for part in Path::new(target).components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                return Err(error::config("checkpoint symlink escapes its workspace"));
            }
        }
    }
    Ok(())
}

#[derive(garde::Validate)]
struct PathText<'a> {
    // limit: FS08
    #[garde(length(bytes, min = 1, max = 4096), custom(path_characters))]
    value: &'a str,
}

fn path_characters<C>(value: &str, _context: &C) -> garde::Result {
    if value.contains('\\') || value.chars().any(char::is_control) {
        Err(garde::Error::new(
            "checkpoint paths cannot contain backslashes or control characters",
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, regular, size, valid_link, valid_path};

    #[test]
    fn guards_reject_non_regular_files_and_unsafe_paths_and_links()
    -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(size(&Entry::Directory), 0);
        assert!(valid_path("a/../b").err().is_some());
        assert!(valid_path("").err().is_some());
        assert!(valid_link("a", "/etc/passwd").err().is_some());
        assert!(valid_link("a/b", "../../escape").err().is_some());
        let dir = tempfile::tempdir()?;
        std::fs::create_dir(dir.path().join("sub"))?;
        let root = super::Dir::open_ambient_dir(dir.path(), cap_std::ambient_authority())?;
        assert!(regular(&root, "sub").err().is_some());
        Ok(())
    }
}
