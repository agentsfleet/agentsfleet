//! The extension records of a quiesce's tar stream, checked before tar reads
//! the stream: tar reads a long name or a long link target whole into memory
//! before it hands on the entry it names, so a forged record's size would be
//! what the host allocates.
//!
//! ```text
//!   header ─► long name or link (`L`, `K`)   at most `PATH_MAX` and its NUL
//!          ─► pax record (`x`, `g`)          refused: the guest agent packs none
//!          ─► sparse file                    its extension blocks stepped over
//!          ─► its data, to the next header
//! ```
//!
//! The walk steps over each entry as tar does, by the size its header gives,
//! so it meets every header tar meets. A pax record could give the next
//! entry another size, so a stream holding one is refused rather than walked
//! differently.

use std::fs::File;
use std::io::{self, Read as _, Seek as _, SeekFrom};

use tar::{GnuExtSparseHeader, Header};

use super::pack::invalid;
use crate::error::Result;

/// The block every tar header and every run of data is laid out in.
const BLOCK: u64 = 512;
/// Linux's `PATH_MAX` (`linux/limits.h`), the longest path a system call
/// takes, and the NUL a long name record ends with: a saved tree names no
/// longer path, and a record that claims more is forged.
const LONG_NAME_MOST: u64 = 4096 + 1;
/// Why a stream's extension records are not ones a save reads.
const LONG_NAME: &str = "a long name record is longer than any path";
const PAX_RECORD: &str = "a pax record, which the guest agent never packs";

/// Refuses the stream `spool` holds, read from its start, when a long name
/// or link record is longer than [`LONG_NAME_MOST`] or any pax record is in
/// it. A stream that ends early is left for tar to refuse.
///
/// # Errors
/// A record is refused, or the spool would not read.
pub(super) fn check(spool: &mut File) -> Result<()> {
    let mut block = [0; 512];
    while whole(spool, &mut block)? && block.iter().any(|byte| *byte != 0) {
        let header = Header::from_byte_slice(&block);
        let kind = header.entry_type();
        let size = header.entry_size()?;
        if kind.is_pax_local_extensions() || kind.is_pax_global_extensions() {
            return Err(invalid(PAX_RECORD));
        }
        if (kind.is_gnu_longname() || kind.is_gnu_longlink()) && size > LONG_NAME_MOST {
            return Err(invalid(LONG_NAME));
        }
        if kind.is_gnu_sparse() && header.as_gnu().is_some_and(tar::GnuHeader::is_extended) {
            step_over_sparse_blocks(spool)?;
        }
        let data = size.div_ceil(BLOCK).saturating_mul(BLOCK);
        spool.seek(SeekFrom::Current(i64::try_from(data).unwrap_or(i64::MAX)))?;
    }
    Ok(())
}

/// Reads the sparse extension blocks that follow a sparse file's header,
/// each saying whether another follows.
fn step_over_sparse_blocks(spool: &mut File) -> Result<()> {
    let mut extension = GnuExtSparseHeader::new();
    while whole(spool, extension.as_mut_bytes())? && extension.is_extended() {}
    Ok(())
}

/// Fills `block` from `spool`; whether it was filled, the stream ending
/// before it was.
fn whole(spool: &mut File, block: &mut [u8; 512]) -> io::Result<bool> {
    match spool.read_exact(block) {
        Ok(()) => Ok(true),
        Err(ended) if ended.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(failed) => Err(failed),
    }
}

#[cfg(test)]
#[path = "tests/headers.rs"]
mod tests;
