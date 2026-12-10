//! Direct streaming unpack into a `cap_std` directory handle with zero
//! temporary archive spool, sparse-hole preservation, set-id stripping,
//! deepest-first directory permissions, and automatic cleanup on abort or error.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use cap_std::fs::{Dir, OpenOptions, Permissions, PermissionsExt as _};

use super::stream_io::{
    ActiveFile, DETAIL_NO_OPEN_FILE, check_open, depth, invalid_data, is_root, join_at,
    wipe_contents,
};
use super::unpack::{clear, normalized, resolves_inside};
use super::{CURRENT_DIRECTORY, PERMISSION_BITS, Parents, confined, regular};
use crate::Imported;
use crate::error::{self, Result};
use crate::protocol::ImportEntryKind;

/// Stateful single-pass unpacker confined to one `cap_std::fs::Dir` handle.
///
/// Any error, explicit [`StreamUnpacker::abort`], or drop before
/// [`StreamUnpacker::commit`] wipes partial writes so no half-imported tree
/// remains on disk.
pub struct StreamUnpacker {
    dir: Dir,
    at: PathBuf,
    clean_target: bool,
    created_root: bool,
    closed: Arc<AtomicBool>,
    active: Option<ActiveFile>,
    deferred_dirs: Vec<(PathBuf, u32)>,
    created_entries: Vec<PathBuf>,
    created_dirs: Vec<PathBuf>,
    imported: Imported,
    committed: bool,
}

impl StreamUnpacker {
    /// Opens a direct streaming unpack under `at` inside `dir`.
    ///
    /// When `clean_target` is true, any existing contents under `at` are wiped
    /// before unpacking begins, and any subsequent error or abort wipes `at`.
    ///
    /// # Errors
    /// Connection already closed, or target directory could not be prepared.
    pub fn open(
        dir: Dir,
        at: PathBuf,
        clean_target: bool,
        closed: Arc<AtomicBool>,
    ) -> Result<Self> {
        check_open(&closed)?;
        let existed = dir.symlink_metadata(&at).is_ok();
        if clean_target && existed {
            wipe_contents(&dir, &at)?;
        }
        dir.create_dir_all(&at).map_err(confined)?;
        Ok(Self {
            dir,
            at,
            clean_target,
            created_root: !existed,
            closed,
            active: None,
            deferred_dirs: Vec::new(),
            created_entries: Vec::new(),
            created_dirs: Vec::new(),
            imported: Imported::default(),
            committed: false,
        })
    }

    /// Creates or opens the next entry in the stream; closes any prior open file.
    ///
    /// # Errors
    /// Path traversal, escaping symlink, short prior file, closed connection, or
    /// I/O refusal. Any error cleans up partial writes before returning.
    pub fn entry(&mut self, path: &str, mode: u32, kind: ImportEntryKind<'_>) -> Result<()> {
        if let Err(failure) = self.apply_entry(path, mode, kind) {
            self.cleanup();
            return Err(failure);
        }
        Ok(())
    }

    /// Writes `data` to the currently open regular file, keeping all-zero blocks
    /// as sparse holes on disk.
    ///
    /// # Errors
    /// No open file, overrun past declared file size, closed connection, or I/O error.
    pub fn chunk(&mut self, data: &[u8]) -> Result<()> {
        if let Err(failure) = self.apply_chunk(data) {
            self.cleanup();
            return Err(failure);
        }
        Ok(())
    }

    /// Advances the currently open regular file by `bytes` of sparse zeros.
    ///
    /// # Errors
    /// No open file, overrun past declared file size, closed connection, or I/O error.
    pub fn hole(&mut self, bytes: u64) -> Result<()> {
        if let Err(failure) = self.apply_hole(bytes) {
            self.cleanup();
            return Err(failure);
        }
        Ok(())
    }

    /// Finalizes the last open file and applies deferred directory modes deepest-first.
    ///
    /// # Errors
    /// Short last file, closed connection, or permission update error.
    pub fn commit(mut self) -> Result<Imported> {
        if let Err(failure) = self.apply_commit() {
            self.cleanup();
            return Err(failure);
        }
        self.committed = true;
        Ok(self.imported)
    }

    /// Aborts the stream and removes all partial writes.
    pub fn abort(mut self) {
        self.cleanup();
        self.committed = true;
    }

    fn apply_entry(&mut self, path: &str, mode: u32, kind: ImportEntryKind<'_>) -> Result<()> {
        check_open(&self.closed)?;
        self.finish_active()?;
        let rel = normalized(Path::new(path))?;
        let mode = mode & PERMISSION_BITS;
        let full = join_at(&self.at, &rel);
        match kind {
            ImportEntryKind::Directory => {
                if rel.as_os_str().is_empty() {
                    return Ok(());
                }
                self.ensure_dir_chain(&full)?;
                self.deferred_dirs.push((full, mode));
                self.imported.entries += 1;
            }
            ImportEntryKind::File { size } => {
                if rel.as_os_str().is_empty() {
                    return Err(error::path_refused());
                }
                self.open_regular(&full, mode, size)?;
                self.imported.entries += 1;
                self.imported.bytes = self.imported.bytes.saturating_add(size);
            }
            ImportEntryKind::Symlink { target } => {
                self.create_symlink(&rel, &full, target.as_ref())?;
            }
            ImportEntryKind::Hardlink { source } => {
                self.create_hardlink(&rel, &full, source.as_ref())?;
            }
        }
        Ok(())
    }

    fn create_symlink(&mut self, rel: &Path, full: &Path, target: &str) -> Result<()> {
        if rel.as_os_str().is_empty() {
            return Err(error::path_refused());
        }
        let target_path = Path::new(target);
        if target_path.is_absolute() || !resolves_inside(full.parent(), target_path) {
            return Err(error::path_refused());
        }
        self.ensure_parent_dirs(full)?;
        clear(&self.dir, full)?;
        self.dir.symlink(target_path, full).map_err(confined)?;
        self.created_entries.push(full.to_path_buf());
        self.imported.entries += 1;
        Ok(())
    }

    fn create_hardlink(&mut self, rel: &Path, full: &Path, source: &str) -> Result<()> {
        if rel.as_os_str().is_empty() {
            return Err(error::path_refused());
        }
        let src_rel = normalized(Path::new(source))?;
        if src_rel.as_os_str().is_empty() {
            return Err(error::path_refused());
        }
        let src_full = join_at(&self.at, &src_rel);
        self.ensure_parent_dirs(full)?;
        clear(&self.dir, full)?;
        self.dir
            .hard_link(&src_full, &self.dir, full)
            .map_err(confined)?;
        self.created_entries.push(full.to_path_buf());
        self.imported.entries += 1;
        Ok(())
    }

    fn open_regular(&mut self, full: &Path, mode: u32, size: u64) -> Result<()> {
        self.ensure_parent_dirs(full)?;
        clear(&self.dir, full)?;
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        let file = regular(&self.dir, full, &mut options, Parents::Keep)?;
        self.created_entries.push(full.to_path_buf());
        self.active = Some(ActiveFile::new(file, mode, size));
        Ok(())
    }

    fn apply_chunk(&mut self, data: &[u8]) -> Result<()> {
        check_open(&self.closed)?;
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| invalid_data(DETAIL_NO_OPEN_FILE))?;
        active.write_chunk(data)
    }

    fn apply_hole(&mut self, bytes: u64) -> Result<()> {
        check_open(&self.closed)?;
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| invalid_data(DETAIL_NO_OPEN_FILE))?;
        active.write_hole(bytes)
    }

    fn finish_active(&mut self) -> Result<()> {
        self.active.take().map_or(Ok(()), ActiveFile::finish)
    }

    fn apply_commit(&mut self) -> Result<()> {
        check_open(&self.closed)?;
        self.finish_active()?;
        let mut dirs = std::mem::take(&mut self.deferred_dirs);
        // Deepest first: a read-only directory must still allow setting permissions
        // on its children before losing write permission itself.
        dirs.sort_by_key(|(left, _)| std::cmp::Reverse(depth(left)));
        for (path, mode) in dirs {
            self.dir
                .set_permissions(&path, Permissions::from_mode(mode))
                .map_err(confined)?;
        }
        Ok(())
    }

    fn ensure_parent_dirs(&mut self, full: &Path) -> Result<()> {
        if let Some(parent) = full.parent()
            && !parent.as_os_str().is_empty()
            && parent != Path::new(CURRENT_DIRECTORY)
        {
            self.ensure_dir_chain(parent)?;
        }
        Ok(())
    }

    fn ensure_dir_chain(&mut self, path: &Path) -> Result<()> {
        let mut cursor = PathBuf::new();
        for component in path.components() {
            if component == Component::CurDir {
                continue;
            }
            cursor.push(component);
            match self.dir.symlink_metadata(&cursor) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err(error::path_refused()),
                Err(missing) if missing.kind() == io::ErrorKind::NotFound => {
                    self.dir.create_dir(&cursor).map_err(confined)?;
                    self.created_dirs.push(cursor.clone());
                }
                Err(failure) => return Err(confined(failure)),
            }
        }
        Ok(())
    }

    fn cleanup(&mut self) {
        self.active = None;
        for (path, _) in &self.deferred_dirs {
            let _restored = self
                .dir
                .set_permissions(path, Permissions::from_mode(0o700));
        }
        for path in &self.created_dirs {
            let _restored = self
                .dir
                .set_permissions(path, Permissions::from_mode(0o700));
        }
        if self.clean_target {
            let _wiped = wipe_contents(&self.dir, &self.at);
            if self.created_root && !is_root(&self.at) {
                let _removed = self.dir.remove_dir(&self.at);
            }
            return;
        }
        for entry in self.created_entries.drain(..).rev() {
            let _removed = self.dir.remove_file(&entry);
        }
        self.created_dirs
            .sort_by_key(|left| std::cmp::Reverse(depth(left)));
        for dir in self.created_dirs.drain(..) {
            let _removed = self.dir.remove_dir(&dir);
        }
        if self.created_root && !is_root(&self.at) {
            let _removed = self.dir.remove_dir(&self.at);
        }
    }
}

impl Drop for StreamUnpacker {
    fn drop(&mut self) {
        if !self.committed {
            self.cleanup();
        }
    }
}

impl std::fmt::Debug for StreamUnpacker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamUnpacker")
            .field("at", &self.at)
            .field("clean_target", &self.clean_target)
            .field("committed", &self.committed)
            .finish_non_exhaustive()
    }
}
