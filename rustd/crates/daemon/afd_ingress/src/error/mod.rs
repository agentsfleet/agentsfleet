//! The one error type this crate returns, and what each failure tells a caller.
//!
//! Same shape as [`afd_vault::Error`] and `afd_db::Error`
//! (`M-ERRORS-CANONICAL-STRUCTS`, with the workspace's declared divergence): a
//! struct carrying a captured backtrace over a private kind, with the code and
//! the sentence decided together in one table rather than spelled at each
//! `fail` site.
//!
//! # Nothing a SENDER did wrong is an error here
//!
//! A delivery with no signature, a stale timestamp, a fleet with no configured
//! secret — none of those reach this type. They are `af_webhook::Verdict`, or
//! an `Ok(None)`, because nothing failed: the wall did its job and the ingress
//! answers a refusal. What lives here is the other half — THIS side being
//! broken. Keeping them apart is what stops an operator's alert on `Error`
//! from firing every time an internet scanner probes `/v1/webhooks/{id}`
//! (RULE ECL), and it is the same split `af_webhook::verdict` draws one layer
//! up.
//!
//! The one apparent exception proves it: [`ErrorKind::ConfigUnreadable`] is a
//! trigger row or grant scope THIS daemon stored and can no longer parse, which
//! is an operator's incident and not a sender's.

use af_core::error_code::{self, ErrorCode};

pub mod detail;
mod raise;

#[cfg(feature = "test-util")]
pub use self::raise::one_of_each_kind;
pub(crate) use self::raise::{query, row_unreadable, stored_status, stored_trigger};

/// The result every fallible function in this crate returns.
///
/// One alias per crate, defaulted to this crate's own [`Error`], so a reader
/// never has to check WHICH error a signature returns to know it is this one
/// (`RUST_ERROR_STANDARD` rule 1).
pub type Result<T, E = Error> = core::result::Result<T, E>;

af_core::error_shell!(
    /// An ingress failure, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

/// What actually went wrong. Crate-visible so a raise site can name the variant.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    #[error("the datastore holding the fleet row would not answer")]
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

    #[error("the vault would not open this fleet's signing secret")]
    Vault {
        #[source]
        source: afd_vault::Error,
    },

    /// The delivery's acceptance could not be recorded.
    ///
    /// Replaces the queue variant this crate used to carry: a queue that will
    /// not take the entry no longer fails a delivery, because the ledger row
    /// is already durable and the replay sweeper owes it an entry. What is
    /// left here is the database refusing the row, which IS a delivery this
    /// daemon did not accept — and a sender told so will send it again.
    #[error("the delivery could not be admitted")]
    TurnWrite {
        #[source]
        source: afd_turns::Error,
    },

    #[error("a stored trigger row or grant scope no longer parses")]
    ConfigUnreadable {
        #[source]
        source: af_fleet_runtime::Error,
    },

    /// A column of the fleet row this build cannot make sense of.
    ///
    /// A status spelled by a newer daemon, or a `workspace_id` that is not a
    /// canonical identifier. Neither is defaulted past: the status because
    /// reading a state this build does not understand as `archived` would let
    /// it act on the wrong one, and the workspace because the column is a
    /// NOT NULL foreign key, so a value that will not parse is a broken
    /// invariant rather than a race.
    #[error("the fleet row's {column} is not a value this build can read")]
    RowUnreadable {
        /// The column, so an operator knows which one to go and look at.
        column: &'static str,
    },

    /// A `fleet.triggers` row whose stored kind this build does not know.
    #[error("a stored trigger row holds a kind this build cannot read")]
    TriggerUnreadable {
        /// serde's position and expected type; never the text it read.
        #[source]
        source: af_core::json::Unreadable,
    },

    /// The entropy a row identifier is minted from could not be drawn.
    #[error("the entropy a row identifier is minted from could not be drawn")]
    Entropy {
        #[source]
        source: af_crypto::error::Error,
    },

    /// A row identifier could not be minted from the current instant.
    #[error("a row identifier could not be minted")]
    Identifier {
        #[source]
        source: af_core::error::Error,
    },

    /// A notice's delivery could not be recorded.
    #[error("the notice could not be owed")]
    Delivery {
        #[source]
        source: afd_outbound::error::Error,
    },
}

/// The columns [`ErrorKind::RowUnreadable`] can name, one spelling each.
pub(crate) const COLUMN_STATUS: &str = "status";
/// See [`COLUMN_STATUS`].
pub(crate) const COLUMN_FLEET: &str = "id";

impl Error {
    /// The code and the sentence, decided together — see the module note.
    fn answer(&self) -> (ErrorCode, &'static str) {
        match self.kind() {
            ErrorKind::Datastore { .. } => (
                error_code::INTERNAL_DB_UNAVAILABLE,
                detail::DATABASE_UNAVAILABLE,
            ),
            // The ledger already decided what a caller is told, and answering
            // a second sentence for one condition is the drift the shared
            // constants in `af_core::error` exist to prevent. It carries the
            // 503-versus-500 distinction the dashboard's retry turns on.
            ErrorKind::TurnWrite { source } => (source.code(), source.detail()),
            // The vault and delivery ledgers decide which of their failures are
            // datastore outages; the sentence follows the code they chose.
            ErrorKind::Vault { source } if source.is_datastore_unavailable() => (
                error_code::INTERNAL_DB_UNAVAILABLE,
                detail::DATABASE_UNAVAILABLE,
            ),
            ErrorKind::Delivery { source } if source.is_datastore_unavailable() => (
                error_code::INTERNAL_DB_UNAVAILABLE,
                detail::DATABASE_UNAVAILABLE,
            ),
            ErrorKind::Query { source, .. } => afd_db::error::query_answer(
                source,
                error_code::INTERNAL_DB_QUERY,
                detail::DATABASE_UNAVAILABLE,
                detail::DATABASE_ERROR,
            ),
            ErrorKind::RowUnreadable { .. } | ErrorKind::TriggerUnreadable { .. } => {
                (error_code::INTERNAL_DB_QUERY, detail::DATABASE_ERROR)
            }
            // The internal failures, one fixed sentence. Naming which of them
            // it was would tell whoever provoked it something about this
            // deployment's stored state, and a webhook sender is exactly the
            // caller who must not learn it.
            ErrorKind::Vault { .. }
            | ErrorKind::ConfigUnreadable { .. }
            | ErrorKind::Entropy { .. }
            | ErrorKind::Identifier { .. }
            | ErrorKind::Delivery { .. } => (
                error_code::INTERNAL_OPERATION_FAILED,
                detail::OPERATION_FAILED,
            ),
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

    /// Whether a datastore behind this crate could not be reached.
    ///
    /// The question the HTTP edge turns on: an outage is this instance's to
    /// report as a 503, where every other failure here is a 500 (RULE ECL).
    /// Both stores count — a fleet row this daemon cannot read and a ledger
    /// it cannot commit to are the same incident to a sender that will retry.
    #[must_use]
    pub fn is_datastore_unavailable(&self) -> bool {
        match self.kind() {
            ErrorKind::Datastore { .. } => true,
            ErrorKind::Vault { source } => source.is_datastore_unavailable(),
            ErrorKind::TurnWrite { source } => source.is_datastore_unavailable(),
            ErrorKind::Delivery { source } => source.is_datastore_unavailable(),
            _reachable => false,
        }
    }
}
