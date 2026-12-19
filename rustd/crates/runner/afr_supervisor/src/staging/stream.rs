//! Streams a host staging directory straight into the guest agent's
//! `fs/import_stream` with zero host or guest archive spool.
//!
//! Entries traverse in sorted child order, preserving permission bits,
//! symlinks, hardlinks, and sparse zero runs within bounded frames.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{self, Read as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use af_guest_wire::Imported;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{ImportEntryKind, transfer_chunk_bytes};
use af_guest_wire::tree::{CURRENT_DIRECTORY, Parents, confined, regular};
use afr_guest_client::GuestAgent;
use bytes::Bytes;
use cap_std::fs::{Dir, OpenOptions, PermissionsExt as _};
use tokio::sync::mpsc;

/// Permission bits preserved on imported entries (strip set-id and sticky bits).
const PERMISSION_BITS: u32 = 0o777;
/// Read buffer ceiling for sparse-hole detection while streaming host files.
const HOLE_SCAN_BYTES: usize = 64 * 1024;
/// Bounded channel depth between the blocking directory walker and async sender.
const STREAM_BUFFER: usize = 4;

enum StreamItem {
    Entry {
        path: String,
        mode: u32,
        entry: ImportEntryKind<'static>,
    },
    Chunk(Bytes),
    Hole(u64),
}

/// Streams every entry inside `dir` directly into `agent` under `at` via
/// `fs/import_stream` without writing a tar spool on host or guest.
///
/// # Errors
/// Any entry could not be read or the guest agent refused the stream; the
/// transfer is aborted before returning the failure.
pub(super) async fn import_dir(dir: Dir, agent: &dyn GuestAgent, at: &str) -> Result<Imported> {
    let transfer_id = agent.import_stream_open(at, false).await?;
    let chunk_limit = transfer_chunk_bytes(agent.sizes().max_frame_bytes).max(1);
    let outcome = stream_dir(dir, agent, transfer_id, chunk_limit).await;
    match outcome {
        Ok(()) => agent.import_stream_commit(transfer_id).await,
        Err(failure) => {
            let _aborted = agent.import_stream_abort(transfer_id).await;
            Err(failure)
        }
    }
}

async fn stream_dir(
    dir: Dir,
    agent: &dyn GuestAgent,
    transfer_id: u64,
    chunk_limit: usize,
) -> Result<()> {
    let (tx, mut rx) = mpsc::channel::<Result<StreamItem>>(STREAM_BUFFER);
    let walker = tokio::task::spawn_blocking(move || {
        let mut walk = Walker {
            tx: &tx,
            chunk_limit,
            named: HashMap::new(),
        };
        if let Err(failure) = walk.children(&dir, Path::new("")) {
            let _gone = tx.blocking_send(Err(failure));
        }
    });
    let mut result = Ok(());
    while let Some(item) = rx.recv().await {
        let step = match item {
            Ok(StreamItem::Entry { path, mode, entry }) => {
                agent
                    .import_stream_entry(transfer_id, &path, mode, entry)
                    .await
            }
            Ok(StreamItem::Chunk(data)) => agent.import_stream_chunk(transfer_id, data).await,
            Ok(StreamItem::Hole(bytes)) => agent.import_stream_hole(transfer_id, bytes).await,
            Err(failure) => Err(failure),
        };
        if let Err(failure) = step {
            result = Err(failure);
            break;
        }
    }
    drop(rx);
    let _joined = walker.await;
    result
}

struct Walker<'a> {
    tx: &'a mpsc::Sender<Result<StreamItem>>,
    chunk_limit: usize,
    named: HashMap<(u64, u64), String>,
}

impl Walker<'_> {
    fn send(&self, item: StreamItem) -> Result<()> {
        self.tx
            .blocking_send(Ok(item))
            .map_err(|_gone| io::Error::from(io::ErrorKind::BrokenPipe).into())
    }

    fn children(&mut self, dir: &Dir, path: &Path) -> Result<()> {
        self.children_at(dir, path, 0)
    }

    fn children_at(&mut self, dir: &Dir, path: &Path, depth: usize) -> Result<()> {
        const MAX_WALK_DEPTH: usize = 256;
        if depth >= MAX_WALK_DEPTH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "workspace directory nesting exceeded maximum depth",
            )
            .into());
        }
        let listed = if path.as_os_str().is_empty() {
            Path::new(CURRENT_DIRECTORY)
        } else {
            path
        };
        let mut names = Vec::new();
        for entry in dir.read_dir(listed).map_err(confined)? {
            names.push(entry?.file_name());
        }
        names.sort();
        for name in names {
            self.entry(dir, &path.join(name), depth.saturating_add(1))?;
        }
        Ok(())
    }

    fn entry(&mut self, dir: &Dir, path: &Path, depth: usize) -> Result<()> {
        let found = dir.symlink_metadata(path).map_err(confined)?;
        let mode = found.permissions().mode() & PERMISSION_BITS;
        let path_str = utf8_path(path)?;
        let kind = found.file_type();
        if kind.is_symlink() {
            let target = dir.read_link_contents(path).map_err(confined)?;
            let target = utf8_path(&target)?;
            return self.send(StreamItem::Entry {
                path: path_str,
                mode,
                entry: ImportEntryKind::Symlink {
                    target: Cow::Owned(target),
                },
            });
        }
        if kind.is_dir() {
            self.send(StreamItem::Entry {
                path: path_str,
                mode,
                entry: ImportEntryKind::Directory,
            })?;
            return self.children_at(dir, path, depth);
        }
        if kind.is_file() {
            return self.file(dir, path, path_str, mode);
        }
        Ok(())
    }

    fn file(&mut self, dir: &Dir, path: &Path, path_str: String, mode: u32) -> Result<()> {
        let mut file = regular(dir, path, OpenOptions::new().read(true), Parents::Keep)?.into_std();
        let found = file.metadata()?;
        let identity = (found.nlink() > 1).then(|| (found.dev(), found.ino()));
        if let Some(first) = identity.and_then(|key| self.named.get(&key)) {
            return self.send(StreamItem::Entry {
                path: path_str,
                mode,
                entry: ImportEntryKind::Hardlink {
                    source: Cow::Owned(first.clone()),
                },
            });
        }
        self.send(StreamItem::Entry {
            path: path_str.clone(),
            mode,
            entry: ImportEntryKind::File { size: found.len() },
        })?;
        self.stream_file(&mut file)?;
        if let Some(key) = identity {
            self.named.insert(key, path_str);
        }
        Ok(())
    }

    fn stream_file(&self, file: &mut std::fs::File) -> Result<()> {
        let block = self.chunk_limit.clamp(1, HOLE_SCAN_BYTES);
        let mut buf = vec![0_u8; block];
        let mut pending_hole = 0_u64;
        loop {
            let read = file.read(&mut buf)?;
            if read == 0 {
                break;
            }
            let slice = buf.get(..read).unwrap_or_default();
            if slice.iter().all(|&byte| byte == 0) {
                pending_hole = pending_hole.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            } else {
                if pending_hole > 0 {
                    self.send(StreamItem::Hole(std::mem::take(&mut pending_hole)))?;
                }
                self.send(StreamItem::Chunk(Bytes::copy_from_slice(slice)))?;
            }
        }
        if pending_hole > 0 {
            self.send(StreamItem::Hole(pending_hole))?;
        }
        Ok(())
    }
}

fn utf8_path(path: &Path) -> Result<String> {
    path.to_path_buf()
        .into_os_string()
        .into_string()
        .map_err(|_non_utf8| io::Error::new(io::ErrorKind::InvalidData, "path is not UTF-8").into())
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod stream_tests;
