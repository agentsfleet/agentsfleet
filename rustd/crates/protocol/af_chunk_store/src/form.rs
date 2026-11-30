//! How a stored object holds its chunk: compressed when that shrinks it, the
//! chunk as it is otherwise, and a trailing byte that says which.
//!
//! ```text
//!   chunk ─► lz4 block ─► shorter? ─► yes: seal(lz4 block)  ─► sealed ‖ 0x01
//!                                 └─► no:  seal(chunk)      ─► sealed ‖ 0x00
//! ```
//!
//! The byte rides outside the ciphertext, so a restore knows how to open the
//! object before it opens it, and the cipher binds the same choice into its
//! associated data: a flipped byte fails the tag. The byte trails rather than
//! leads because the sealed buffer then grows in place and is never copied.

use af_crypto::secret::SecretBytes;
use zeroize::Zeroizing;

use crate::error::{Result, refused};

/// What the stored form adds to the sealed bytes: the one byte naming it.
pub(crate) const FORM_BYTES: u64 = 1;

/// How the sealed bytes hold the chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// The chunk as it is: compression did not shrink it.
    Uncompressed,
    /// An LZ4 block of the chunk; its size is the registration's.
    Lz4,
}

impl Form {
    /// The trailing byte that names this form.
    pub(crate) const fn byte(self) -> u8 {
        match self {
            Self::Uncompressed => 0,
            Self::Lz4 => 1,
        }
    }

    /// The form a trailing byte names.
    ///
    /// # Errors
    /// The byte names no form.
    pub(crate) fn of(byte: u8) -> Result<Self> {
        match byte {
            0 => Ok(Self::Uncompressed),
            1 => Ok(Self::Lz4),
            _ => Err(refused("checkpoint stored form is unknown")),
        }
    }

    /// The label the cipher's associated data binds. An uncompressed chunk's
    /// is empty, the field the format held before chunks were compressed.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Uncompressed => "",
            Self::Lz4 => "lz4_block",
        }
    }
}

/// The bytes to seal for `chunk`, and the form they take: its LZ4 block when
/// that is shorter, the chunk itself otherwise.
pub(crate) fn compress(chunk: Zeroizing<Vec<u8>>) -> (Form, Zeroizing<Vec<u8>>) {
    // The encoder sizes its block to the worst case once and truncates it,
    // so no copy of the block is left behind unwiped.
    let block = Zeroizing::new(lz4_flex::block::compress(&chunk));
    if block.len() < chunk.len() {
        (Form::Lz4, block)
    } else {
        (Form::Uncompressed, chunk)
    }
}

/// The chunk `opened` holds in `form`, which must be `size` bytes.
///
/// # Errors
/// The block does not decode, or decodes to fewer than `size` bytes.
pub(crate) fn decompress(form: Form, opened: SecretBytes, size: usize) -> Result<SecretBytes> {
    match form {
        Form::Uncompressed => Ok(opened),
        Form::Lz4 => {
            let mut chunk = Zeroizing::new(vec![0; size]);
            let length = lz4_flex::block::decompress_into(opened.expose(), &mut chunk)?;
            if length != size {
                return Err(refused("checkpoint compressed chunk is short of its size"));
            }
            Ok(SecretBytes::new(std::mem::take(&mut *chunk)))
        }
    }
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;
