//! The public code and sentence are selected together.

use super::{Error, ErrorKind, detail};
use af_core::error_code::{self, ErrorCode};

impl Error {
    /// The code and the sentence, decided together.
    pub(super) fn answer(&self) -> (ErrorCode, &'static str) {
        match self.kind() {
            ErrorKind::Patch => (error_code::INVALID_REQUEST, detail::INVALID_PATCH),
            ErrorKind::Precondition => (error_code::FLEET_PRECONDITION, detail::TAG_REQUIRED),
            ErrorKind::Stale { .. } => (error_code::FLEET_STALE, detail::TAG_STALE),
            ErrorKind::Json { .. } => (error_code::INTERNAL_DB_QUERY, detail::DATABASE_ERROR),
            ErrorKind::Invalid { invalid } => (error_code::INVALID_REQUEST, invalid.detail()),
            ErrorKind::Refused { refusal } => (refusal.code(), refusal.detail()),
            ErrorKind::Datastore { .. } => (
                error_code::INTERNAL_DB_UNAVAILABLE,
                detail::DATABASE_UNAVAILABLE,
            ),
            ErrorKind::TurnWrite { source } => (source.code(), source.detail()),
            ErrorKind::Query { source, .. } => afd_db::error::query_answer(
                source,
                error_code::INTERNAL_DB_QUERY,
                detail::DATABASE_UNAVAILABLE,
                detail::DATABASE_ERROR,
            ),
            ErrorKind::RowUnreadable { .. } => {
                (error_code::INTERNAL_DB_QUERY, detail::DATABASE_ERROR)
            }
            ErrorKind::Identifier { .. } => (
                error_code::INTERNAL_OPERATION_FAILED,
                detail::OPERATION_FAILED,
            ),
        }
    }
}
