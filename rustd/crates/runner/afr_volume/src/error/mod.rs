//! What a volume and its device refuse.
//!
//! One error type with `pub type Result<T, E = Error>` beside it, under the
//! `af_core::error_shell!` hull. A chunk its source refused keeps the
//! source's own code; everything else is the registry's internal one, as
//! every runner crate's is (`docs/RUST_ERROR_STANDARD.md`). It crosses the
//! seam as itself, and a refusal in the seam's words still reads as one.

use af_core::error_code::{self, ErrorCode};

af_core::error_shell!(
    /// A volume failure, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

/// Every way this crate fails.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    /// The cache, or a file beside it, refused a call.
    #[error("the volume's cache refused an input/output call")]
    Io {
        /// The operating system's reason.
        #[source]
        source: std::io::Error,
    },

    /// A chunk's source refused it, or could not answer.
    #[error("a chunk of the volume could not be read from its saved generation")]
    Chunk {
        /// The source's reason.
        #[source]
        source: af_chunk_store::Error,
    },

    /// A request reaches past the end of the volume.
    #[error("{length} bytes at {offset} reach past the volume's {bytes}")]
    Past {
        /// Where the request starts.
        offset: u64,
        /// How long it is.
        length: u64,
        /// How long the volume is.
        bytes: u64,
    },

    /// A saved generation names a chunk the volume does not have.
    #[error("the saved generation names chunk {index}, past the volume's {chunks}")]
    Larger {
        /// The chunk it names.
        index: u64,
        /// How many chunks the volume is.
        chunks: u64,
    },

    /// A grow that would shorten the volume.
    #[error("the volume holds {bytes} bytes and cannot be made {asked}")]
    Shorter {
        /// What it was asked to become.
        asked: u64,
        /// How long it is.
        bytes: u64,
    },

    /// A volume that still reads a saved generation cannot be cut anew.
    #[error("the volume still reads the generation it was restored from")]
    Reading,

    /// The volume ended closed: a chunk was refused, so nothing more is
    /// served or saved from it.
    #[error("the volume ended closed after a chunk it could not read")]
    Closed,

    /// A quiesce is still held: one save reads the volume at a time.
    #[error("the volume's last quiesce is still held")]
    Held,

    /// The quiesce is not the one the volume holds.
    #[error("the volume holds no such quiesce")]
    Released,

    /// The block driver refused a control command or a queue.
    #[cfg(target_os = "linux")]
    #[error("the block device could not {operation}")]
    Device {
        /// What was asked of it.
        operation: &'static str,
        /// The driver's reason.
        #[source]
        source: libublk::UblkError,
    },

    /// The device's server ended and could not be attached again.
    #[cfg(target_os = "linux")]
    #[error("the block device's server ended and was not attached again")]
    Detached,

    /// A refusal in the seam's words: a guest agent that would not flush.
    #[error(transparent)]
    Seam {
        /// The seam's refusal.
        source: afr_engine::Error,
    },
}

af_core::error_lifts!(Error, ErrorKind:
    std::io::Error => Io,
    af_chunk_store::Error => Chunk,
);

/// The one alias every signature in this crate spells.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// The registry code this failure is logged under.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self.kind() {
            ErrorKind::Chunk { source } => source.code(),
            ErrorKind::Seam { source } => source.code(),
            ErrorKind::Closed => error_code::RUN_CHECKPOINT_INCOMPATIBLE,
            ErrorKind::Io { .. }
            | ErrorKind::Past { .. }
            | ErrorKind::Larger { .. }
            | ErrorKind::Shorter { .. }
            | ErrorKind::Reading
            | ErrorKind::Held
            | ErrorKind::Released => error_code::INTERNAL_OPERATION_FAILED,
            #[cfg(target_os = "linux")]
            ErrorKind::Device { .. } | ErrorKind::Detached => error_code::INTERNAL_OPERATION_FAILED,
        }
    }

    /// Whether the volume ended closed, which ends its sandbox.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        matches!(self.kind(), ErrorKind::Closed)
    }

    /// The seam refusal this failure is, when it is one.
    #[must_use]
    pub const fn seam(&self) -> Option<&afr_engine::Error> {
        match self.kind() {
            ErrorKind::Seam { source } => Some(source),
            _other => None,
        }
    }
}

impl afr_engine::EngineFailure for Error {
    fn seam(&self) -> Option<&afr_engine::Error> {
        Self::seam(self)
    }
}

impl From<Error> for afr_engine::Error {
    fn from(error: Error) -> Self {
        Self::engine(error)
    }
}

impl From<afr_engine::Error> for Error {
    fn from(source: afr_engine::Error) -> Self {
        ErrorKind::Seam { source }.into()
    }
}

/// A request for `length` bytes at `offset` of a volume of `bytes`.
pub(crate) fn past(offset: u64, length: u64, bytes: u64) -> Error {
    ErrorKind::Past {
        offset,
        length,
        bytes,
    }
    .into()
}

/// A generation naming chunk `index` of a volume of `chunks`.
pub(crate) fn larger(index: u64, chunks: u64) -> Error {
    ErrorKind::Larger { index, chunks }.into()
}

/// The volume ended closed.
pub(crate) fn closed() -> Error {
    ErrorKind::Closed.into()
}

/// A quiesce is still held.
pub(crate) fn held() -> Error {
    ErrorKind::Held.into()
}

/// No such quiesce is held.
pub(crate) fn released() -> Error {
    ErrorKind::Released.into()
}

/// The block driver refused `operation`.
#[cfg(target_os = "linux")]
pub(crate) fn device(operation: &'static str) -> impl FnOnce(libublk::UblkError) -> Error {
    move |source| ErrorKind::Device { operation, source }.into()
}

/// The device's server ended and was not attached again.
#[cfg(target_os = "linux")]
pub(crate) fn detached() -> Error {
    ErrorKind::Detached.into()
}

/// A grow to `asked` bytes of a volume that holds `bytes`, which is more.
pub(crate) fn shorter(asked: u64, bytes: u64) -> Error {
    ErrorKind::Shorter { asked, bytes }.into()
}

/// A volume that still reads the generation it was restored from.
pub(crate) fn reading() -> Error {
    ErrorKind::Reading.into()
}
