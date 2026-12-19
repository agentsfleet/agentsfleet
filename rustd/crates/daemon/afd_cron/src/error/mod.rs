//! The one error type this crate returns, and what each failure tells a caller.

use af_core::error_code::ErrorCode;

mod answer;
mod condition;
pub mod detail;
mod raise;

#[cfg(feature = "test-util")]
pub use self::raise::one_of_each_kind;

pub(crate) use self::raise::{query, row_unreadable};

/// The result every fallible function in this crate returns.
pub type Result<T, E = Error> = core::result::Result<T, E>;

af_core::error_shell!(
    /// A schedule or timer failure, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

/// What actually went wrong. Crate-visible so a raise site can name the variant.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    #[error("the schedule patch names none of its own fields")]
    Patch,
    #[error("a conditional schedule edit requires its current tag")]
    Precondition,
    #[error("the schedule tag is stale")]
    Stale { etag: String },
    #[error("a schedule fire body could not be encoded")]
    Json {
        #[source]
        source: serde_json::Error,
    },
    #[error("schedule input is invalid: {invalid:?}")]
    Invalid { invalid: crate::Invalid },
    #[error("schedule mutation refused: {refusal:?}")]
    Refused { refusal: crate::Refused },
    #[error("the datastore holding the schedule row would not answer")]
    Datastore {
        #[source]
        source: afd_db::Error,
    },
    #[error("statement failed during {context}")]
    Query {
        context: &'static str,
        #[source]
        source: sqlx::Error,
    },
    #[error("a schedule identifier could not be minted")]
    Identifier {
        #[source]
        source: af_crypto::error::Error,
    },
    #[error("the fire could not be admitted")]
    TurnWrite {
        #[source]
        source: afd_turns::Error,
    },
    #[error("the schedule row's {column} is not a value this build can read")]
    RowUnreadable { column: &'static str },
}

/// Column name for unreadable `desired_status` rows.
pub(crate) const COLUMN_DESIRED_STATUS: &str = "desired_status";

impl Error {
    /// Whether retrying the operation could succeed.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        self.is_datastore_unavailable()
    }

    /// Whether the datastore could not be reached.
    #[must_use]
    pub const fn is_datastore_unavailable(&self) -> bool {
        match self.kind() {
            ErrorKind::Datastore { .. } => true,
            ErrorKind::TurnWrite { source } => source.is_datastore_unavailable(),
            ErrorKind::Patch
            | ErrorKind::Precondition
            | ErrorKind::Stale { .. }
            | ErrorKind::Json { .. }
            | ErrorKind::Invalid { .. }
            | ErrorKind::Refused { .. }
            | ErrorKind::Query { .. }
            | ErrorKind::Identifier { .. }
            | ErrorKind::RowUnreadable { .. } => false,
        }
    }

    /// The registry code this failure answers with.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        self.answer().0
    }

    /// The sentence the caller is told.
    #[must_use]
    pub fn detail(&self) -> &'static str {
        self.answer().1
    }
}
