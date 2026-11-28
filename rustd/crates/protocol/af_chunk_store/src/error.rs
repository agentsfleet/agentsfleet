//! What sealing or checking a chunk refuses, and a source that could not
//! answer.
//!
//! A refusal reads, on the host's journal, as the checkpoint being
//! incompatible with its registration, the code a restore that cannot use a
//! checkpoint already logs; nothing here is a tenant's or a client's to read.
//! A [`crate::ChunkSource`] another crate implements fails as
//! [`unavailable`], under its own failure's code: the failure itself stays
//! with the source's owner, which answers its caller with it.

use af_core::error_code::{self, ErrorCode};

/// The one alias every signature in this crate spells.
pub type Result<T, E = Error> = std::result::Result<T, E>;

af_core::error_shell!(
    /// A chunk that could not be sealed or that failed its check.
    pub struct Error(ErrorKind);
);

/// Every way sealing or checking a chunk fails.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    /// The bytes, or what the daemon handed over with them, are not the ones
    /// it registered.
    #[error("{detail}")]
    Refused {
        /// Which check failed, in words.
        detail: &'static str,
        /// Which check failed, as a log names it.
        check: Check,
    },

    /// The cipher refused the key, or the tag did not authenticate.
    #[error("the chunk could not be sealed or opened")]
    Crypto {
        /// The cipher's reason.
        #[source]
        source: af_crypto::error::Error,
    },

    /// The object's identifier is not one this system mints.
    #[error("the object identifier is not valid")]
    Identifier {
        /// The parser's reason.
        #[source]
        source: af_core::error::Error,
    },

    /// A source another crate implements could not answer; its owner holds
    /// the failure.
    #[error("the chunk source could not answer")]
    Unavailable {
        /// The source's own failure's code.
        code: ErrorCode,
    },

    /// The key or the nonce is not base64.
    #[error("{detail}")]
    Encoding {
        /// Which value.
        detail: &'static str,
        /// The decoder's reason.
        #[source]
        source: base64::DecodeError,
    },
}

af_core::error_lifts!(Error, ErrorKind:
    af_crypto::error::Error => Crypto,
    af_core::error::Error => Identifier,
);

impl Error {
    /// The registry code this failure is logged under.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self.kind() {
            ErrorKind::Refused { .. }
            | ErrorKind::Crypto { .. }
            | ErrorKind::Identifier { .. }
            | ErrorKind::Encoding { .. } => error_code::RUN_CHECKPOINT_INCOMPATIBLE,
            ErrorKind::Unavailable { code } => *code,
        }
    }

    /// Which check refused the object, as a refused chunk's log names it.
    #[must_use]
    pub const fn check(&self) -> Check {
        match self.kind() {
            ErrorKind::Refused { check, .. } => *check,
            ErrorKind::Crypto { .. } => Check::Tag,
            ErrorKind::Identifier { .. } | ErrorKind::Encoding { .. } => Check::Registration,
            ErrorKind::Unavailable { .. } => Check::Source,
        }
    }
}

/// The check a stored object failed before any byte of it was used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Its ciphertext is not the one the daemon registered.
    Ciphertext,
    /// Its tag did not authenticate under the key handed over.
    Tag,
    /// Its plaintext is not the one the daemon registered.
    Plaintext,
    /// What the daemon handed over with it, or what names it, is not usable.
    Registration,
    /// The source it is read from could not answer.
    Source,
}

impl Check {
    /// The spelling a log field carries.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ciphertext => "ciphertext",
            Self::Tag => "tag",
            Self::Plaintext => "plaintext",
            Self::Registration => "registration",
            Self::Source => "source",
        }
    }
}

/// What the daemon handed over, or what a store was asked, is not usable:
/// `detail` says how.
pub(crate) fn refused(detail: &'static str) -> Error {
    failed(Check::Registration, detail)
}

/// A stored object that failed `check`: `detail` says how.
pub(crate) fn failed(check: Check, detail: &'static str) -> Error {
    ErrorKind::Refused { detail, check }.into()
}

/// A source that could not answer, under its own failure's `code`.
#[must_use]
pub fn unavailable(code: ErrorCode) -> Error {
    ErrorKind::Unavailable { code }.into()
}

/// A base64 value that would not decode.
pub(crate) fn encoding(detail: &'static str, source: base64::DecodeError) -> Error {
    ErrorKind::Encoding { detail, source }.into()
}
