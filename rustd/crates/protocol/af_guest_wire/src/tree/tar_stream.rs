//! Streams a tar archive entry by entry into typed `fs/import_stream` frames
//! without buffering the archive on disk, collapsing sparse zero runs into
//! explicit hole advances.

use std::borrow::Cow;
use std::io::{self, Read};

use bytes::Bytes;
use tar::{Archive, EntryType};

use super::unpack::COPY_BYTES;
use crate::error::{self, Result};
use crate::protocol::ImportEntryKind;

/// One item produced while streaming a tar archive to `fs/import_stream`.
#[derive(Debug)]
pub enum TarStreamItem {
    /// Entry declaration preceding its file bytes (if regular).
    Entry {
        /// Raw entry path as carried in the tar header; validated by the guest.
        path: String,
        /// Unix permission bits from the header.
        mode: u32,
        /// Entry kind and size/link target.
        entry: ImportEntryKind<'static>,
    },
    /// Non-zero file data chunk.
    Chunk(Bytes),
    /// Sparse run of zero bytes to seek past.
    Hole(u64),
}

/// Parses a tar stream from `reader` and emits typed [`TarStreamItem`]s in
/// bounded chunks of at most `chunk_bytes`, preserving sparse holes as
/// [`TarStreamItem::Hole`].
///
/// # Errors
/// Invalid tar stream, unsupported entry type (device or pipe), or caller-side
/// emission error.
pub fn feed_tar_stream<R: Read>(
    reader: R,
    chunk_bytes: usize,
    mut emit: impl FnMut(TarStreamItem) -> Result<()>,
) -> Result<()> {
    let chunk_limit = chunk_bytes.max(1);
    let mut archive = Archive::new(reader);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            continue;
        }
        let path = entry.path()?.to_string_lossy().into_owned();
        let mode = entry.header().mode()?;
        let item_kind = match kind {
            EntryType::Directory => ImportEntryKind::Directory,
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                ImportEntryKind::File { size: entry.size() }
            }
            EntryType::Symlink => {
                let target = entry
                    .link_name()?
                    .ok_or_else(error::path_refused)?
                    .to_string_lossy()
                    .into_owned();
                ImportEntryKind::Symlink {
                    target: Cow::Owned(target),
                }
            }
            EntryType::Link => {
                let source = entry
                    .link_name()?
                    .ok_or_else(error::path_refused)?
                    .to_string_lossy()
                    .into_owned();
                ImportEntryKind::Hardlink {
                    source: Cow::Owned(source),
                }
            }
            _other => return Err(error::not_a_file()),
        };
        let is_file = matches!(item_kind, ImportEntryKind::File { .. });
        emit(TarStreamItem::Entry {
            path,
            mode,
            entry: item_kind,
        })?;
        if is_file {
            stream_file_body(&mut entry, chunk_limit, &mut emit)?;
        }
    }
    Ok(())
}

fn stream_file_body(
    reader: &mut impl Read,
    chunk_limit: usize,
    emit: &mut impl FnMut(TarStreamItem) -> Result<()>,
) -> Result<()> {
    let block_size = chunk_limit.clamp(1, COPY_BYTES);
    let mut block = vec![0_u8; block_size];
    let mut pending_hole = 0_u64;
    let mut pending_data = Vec::new();
    loop {
        let read = read_full(reader, &mut block)?;
        if read == 0 {
            flush_data(&mut pending_data, emit)?;
            flush_hole(&mut pending_hole, emit)?;
            return Ok(());
        }
        let bytes = block.get(..read).unwrap_or_default();
        if bytes.iter().all(|&byte| byte == 0) {
            flush_data(&mut pending_data, emit)?;
            pending_hole =
                pending_hole.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        } else {
            flush_hole(&mut pending_hole, emit)?;
            if pending_data.len() + bytes.len() > chunk_limit {
                flush_data(&mut pending_data, emit)?;
            }
            pending_data.extend_from_slice(bytes);
            if pending_data.len() >= chunk_limit {
                flush_data(&mut pending_data, emit)?;
            }
        }
    }
}

fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let got = reader.read(buf.get_mut(filled..).unwrap_or_default())?;
        if got == 0 {
            break;
        }
        filled += got;
    }
    Ok(filled)
}

fn flush_hole(pending: &mut u64, emit: &mut impl FnMut(TarStreamItem) -> Result<()>) -> Result<()> {
    if *pending > 0 {
        let hole = std::mem::take(pending);
        emit(TarStreamItem::Hole(hole))?;
    }
    Ok(())
}

fn flush_data(
    pending: &mut Vec<u8>,
    emit: &mut impl FnMut(TarStreamItem) -> Result<()>,
) -> Result<()> {
    if !pending.is_empty() {
        let data = std::mem::take(pending);
        emit(TarStreamItem::Chunk(Bytes::from(data)))?;
    }
    Ok(())
}
