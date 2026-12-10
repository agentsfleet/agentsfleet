//! Conditional refusals expose only bounded state and the current version.

use super::{Error, ErrorKind};

impl Error {
    /// The fresh tag a stale schedule edit must display to the caller.
    #[must_use]
    pub fn etag(&self) -> Option<&str> {
        match self.kind() {
            ErrorKind::Stale { etag } => Some(etag),
            ErrorKind::Patch
            | ErrorKind::Precondition
            | ErrorKind::Json { .. }
            | ErrorKind::Invalid { .. }
            | ErrorKind::Refused { .. }
            | ErrorKind::Datastore { .. }
            | ErrorKind::Query { .. }
            | ErrorKind::Identifier { .. }
            | ErrorKind::TurnWrite { .. }
            | ErrorKind::RowUnreadable { .. } => None,
        }
    }

    /// Current state for a refusal whose registry status is conflict.
    #[must_use]
    pub const fn current_state(&self) -> Option<&'static str> {
        match self.kind() {
            ErrorKind::Refused { refusal } => refusal.current_state(),
            ErrorKind::Patch
            | ErrorKind::Precondition
            | ErrorKind::Stale { .. }
            | ErrorKind::Json { .. }
            | ErrorKind::Invalid { .. }
            | ErrorKind::Datastore { .. }
            | ErrorKind::Query { .. }
            | ErrorKind::Identifier { .. }
            | ErrorKind::TurnWrite { .. }
            | ErrorKind::RowUnreadable { .. } => None,
        }
    }
}
