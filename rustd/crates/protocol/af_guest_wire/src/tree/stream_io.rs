//! File-level write, sparse-hole seek, and directory-wipe helpers shared by
//! [`super::StreamUnpacker`].

use std::io::{self, Seek as _, SeekFrom, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use cap_std::fs::{Dir, Permissions, PermissionsExt as _};

use super::unpack::COPY_BYTES;
use super::{CURRENT_DIRECTORY, confined};
use crate::error::{self, Result};

/// Chunk or hole arrived without an active regular file open.
pub(super) const DETAIL_NO_OPEN_FILE: &str = "stream chunk arrived with no open regular file";
/// Stream bytes exceeded the declared file size.
const DETAIL_OVERFLOW: &str = "stream bytes exceed declared file size";
/// Stream ended or moved to the next entry before reaching the declared file size.
const DETAIL_SHORT_FILE: &str = "stream ended before declared file size";

/// Currently open regular file receiving sequential chunks and sparse holes.
pub(super) struct ActiveFile {
    file: cap_std::fs::File,
    mode: u32,
    expected_size: u64,
    written: u64,
}

impl ActiveFile {
    pub(super) const fn new(file: cap_std::fs::File, mode: u32, expected_size: u64) -> Self {
        Self {
            file,
            mode,
            expected_size,
            written: 0,
        }
    }

    pub(super) fn write_chunk(&mut self, data: &[u8]) -> Result<()> {
        for slice in data.chunks(COPY_BYTES) {
            let count = u64::try_from(slice.len()).unwrap_or(u64::MAX);
            let next = self
                .written
                .checked_add(count)
                .filter(|&total| total <= self.expected_size)
                .ok_or_else(|| invalid_data(DETAIL_OVERFLOW))?;
            if slice.iter().all(|&byte| byte == 0) {
                self.file.seek(SeekFrom::Start(next))?;
            } else {
                self.file.write_all(slice)?;
            }
            self.written = next;
        }
        Ok(())
    }

    pub(super) fn write_hole(&mut self, bytes: u64) -> Result<()> {
        let next = self
            .written
            .checked_add(bytes)
            .filter(|&total| total <= self.expected_size)
            .ok_or_else(|| invalid_data(DETAIL_OVERFLOW))?;
        self.file.seek(SeekFrom::Start(next))?;
        self.written = next;
        Ok(())
    }

    pub(super) fn finish(self) -> Result<()> {
        if self.written != self.expected_size {
            return Err(invalid_data(DETAIL_SHORT_FILE));
        }
        self.file.set_len(self.expected_size)?;
        self.file
            .set_permissions(Permissions::from_mode(self.mode))?;
        Ok(())
    }
}

pub(super) fn check_open(closed: &AtomicBool) -> Result<()> {
    if closed.load(Ordering::SeqCst) {
        return Err(io::Error::from(io::ErrorKind::ConnectionAborted).into());
    }
    Ok(())
}

pub(super) fn invalid_data(detail: &'static str) -> error::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail).into()
}

pub(super) fn is_root(path: &Path) -> bool {
    path.as_os_str().is_empty() || path == Path::new(CURRENT_DIRECTORY)
}

pub(super) fn join_at(at: &Path, rel: &Path) -> PathBuf {
    if is_root(at) {
        rel.to_path_buf()
    } else if rel.as_os_str().is_empty() {
        at.to_path_buf()
    } else {
        at.join(rel)
    }
}

pub(super) fn depth(path: &Path) -> usize {
    path.components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count()
}

/// Removes every child under `at` inside `dir`, restoring directory write bits
/// before removing read-only subtrees.
pub(super) fn wipe_contents(dir: &Dir, at: &Path) -> Result<()> {
    let target = if is_root(at) {
        Path::new(CURRENT_DIRECTORY)
    } else {
        at
    };
    let entries = match dir.read_dir(target) {
        Ok(entries) => entries,
        Err(missing) if missing.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(failure) => return Err(confined(failure)),
    };
    for entry in entries {
        let entry = entry?;
        let child = join_at(target, Path::new(&entry.file_name()));
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let _writable = dir.set_permissions(&child, Permissions::from_mode(0o700));
            wipe_contents(dir, &child)?;
            dir.remove_dir(&child).map_err(confined)?;
        } else {
            dir.remove_file(&child).map_err(confined)?;
        }
    }
    Ok(())
}
