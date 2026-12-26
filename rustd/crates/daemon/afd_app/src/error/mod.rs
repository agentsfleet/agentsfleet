//! The one error type this crate returns, and what each failure tells a caller.
//!
//! Same shape as [`afd_cron::Error`] and [`afd_ingress::Error`]: a struct
//! carrying a captured backtrace over a private kind, with the code and the
//! sentence decided together in one table rather than spelled at each raise
//! site.
//!
//! # A vendor being down is not the same failure as a vendor saying no
//!
//! [`ErrorKind::VendorUnreachable`] and [`ErrorKind::ExchangeRefused`] are kept
//! apart because a person does different things with them (RULE ECL). The first
//! is "try connecting again in a moment"; the second is an authorization code
//! that will never be redeemable — spent, expired, or minted against a
//! redirect URI this deployment did not send — and starting the flow again is
//! the only thing that can fix it. The table below answers
//! `APP_VENDOR_DEADLINE` for the first and `APP_OAUTH_EXCHANGE_FAILED`
//! for the second, and that split is kept apart rather than collapsed.
//!
//! # Nothing a PERSON did wrong is an error here
//!
//! A forged state, an expired one, a state minted for somebody else, a provider
//! segment this deployment ships no connector for — none of those reach this
//! type. They are refusals the caller renders, because nothing failed: the
//! state machine did its job and answered no. [`crate::state::Rejected`] and
//! [`crate::Unknown`] are those answers.
//!
//! One caller-resolvable state does arrive here: the vault refusing a
//! Disconnect's delete while a model entry still names the credential. The
//! vault raises it as an error inside the Disconnect's transaction, so it is
//! carried as one, and `referenced_by` lets the route render it as the 409 it
//! is.

use af_core::error_code::{self, ErrorCode};

pub mod detail;
pub(crate) mod raise;

#[cfg(feature = "test-util")]
pub use self::raise::one_of_each_kind;

pub(crate) use self::raise::{
    exchange_refused, exchange_unreadable, installation_held_elsewhere,
    installation_listing_refused, installation_unresolved, query,
};

/// The result every fallible function in this crate returns.
///
/// One alias per crate, defaulted to this crate's own [`Error`], so a reader
/// never has to check WHICH error a signature returns to know it is this one
/// (`RUST_ERROR_STANDARD` rule 1).
pub type Result<T, E = Error> = core::result::Result<T, E>;

af_core::error_shell!(
    /// A connector failure, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

/// What actually went wrong. Crate-visible so a raise site can name the variant.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    #[error("the datastore holding the app rows would not answer")]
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

    #[error("the vault would not answer for an app secret")]
    Vault {
        #[source]
        source: afd_vault::Error,
    },

    /// The entropy source would not answer, or produced no usable value.
    ///
    /// One kind for both halves of a mint, because a caller does the same thing
    /// with either: a connect cannot start without a nonce, and neither failure
    /// is one an operator can act on differently.
    #[error("a connect nonce could not be minted")]
    Entropy {
        #[source]
        source: af_crypto::error::Error,
    },

    #[error("a minted app connection identifier is not a canonical one")]
    IdentifierShape {
        #[source]
        source: af_core::error::Error,
    },

    /// The grant's handle would not serialize into the body the vault seals.
    ///
    /// A handle built from strings and integers has no failing case today; a
    /// field added later that can fail is reported here rather than panicking.
    #[error("the app handle would not serialize")]
    HandleUnserializable {
        #[source]
        source: serde_json::Error,
    },

    /// The vendor could not be reached at all.
    ///
    /// A transport failure, a timeout, a name that would not resolve. Nothing
    /// was spent: the authorization code is still redeemable, so the person can
    /// simply try the connect again.
    #[error("the app's provider could not be reached")]
    VendorUnreachable {
        #[source]
        source: reqwest::Error,
    },

    /// The vendor answered, and the answer was no.
    ///
    /// Carries the status because it is the one fact that decides what an
    /// operator does next — a 401 is an app credential to rotate, a 400 is a
    /// code that is spent or a redirect URI that does not match.
    #[error("the app's provider refused the token exchange with status {status}")]
    ExchangeRefused {
        /// The HTTP status, as the vendor sent it.
        status: u16,
    },

    /// The vendor declined to say which installations the token reaches.
    ///
    /// Raised only AFTER the exchange succeeded, which is the whole reason it
    /// is not [`ErrorKind::ExchangeRefused`]: the code has been redeemed and a
    /// token is in hand, so the credential a reader would go check is the one
    /// that just worked. `api.github.com` answering 403 to a request carrying
    /// no `User-Agent` is what made that distinction worth having.
    #[error("the app's provider refused the installation listing with status {status}")]
    InstallationListingRefused {
        /// The HTTP status, as the vendor sent it.
        status: u16,
    },

    /// The vendor answered with a body this build cannot read as a grant.
    ///
    /// Separate from [`ErrorKind::ExchangeRefused`] because it is a separate
    /// fact: the exchange SUCCEEDED as far as the transport is concerned and
    /// what came back is not a token — a Slack `{"ok":false}`, a document
    /// missing the access token, a body that is not JSON at all.
    #[error("the app's provider answered the exchange with no readable grant")]
    GrantUnreadable,
    #[error("the authorized person reaches no single App installation to bind ({reason})")]
    InstallationUnresolved { reason: &'static str },
    #[error("the App installation is already routed to another workspace")]
    InstallationHeldElsewhere,
    #[error("workspace MCP server was not found")]
    McpServerNotFound,
    #[error("workspace MCP server slug is already taken")]
    McpSlugTaken,
    #[error("workspace MCP server endpoint URL is invalid or targets a private address")]
    McpUrlInvalid,
    #[error("workspace vault entry referenced by MCP server was not found")]
    McpSecretNotFound,
    #[error("remote MCP server probe failed: {reason}")]
    McpProbeFailed { reason: &'static str },
    #[error("workspace MCP server version precondition failed")]
    McpVersionConflict,
    #[error("workspace MCP server configuration rejected: {reason}")]
    McpInvalidInput { reason: &'static str },
    #[error("organization MCP vault credential write requires secret:write scope")]
    McpCredentialScopeRequired,
}

impl Error {
    /// Whether starting the connect again could succeed without an operator.
    ///
    /// The question the dashboard asks before it offers a retry link, and the
    /// reason the two vendor variants are separate — see the module note.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(
            self.kind(),
            ErrorKind::VendorUnreachable { .. } | ErrorKind::Datastore { .. }
        )
    }

    /// Whether the vault refused a Disconnect because a model entry still
    /// references the credential.
    ///
    /// The refusal is a conflict the caller resolves, so the route answers it
    /// with a `current_state` where every other failure answers without one.
    #[must_use]
    pub const fn is_still_referenced(&self) -> bool {
        match self.kind() {
            ErrorKind::Vault { source } => source.is_still_referenced(),
            ErrorKind::Datastore { .. }
            | ErrorKind::Query { .. }
            | ErrorKind::Entropy { .. }
            | ErrorKind::IdentifierShape { .. }
            | ErrorKind::HandleUnserializable { .. }
            | ErrorKind::VendorUnreachable { .. }
            | ErrorKind::ExchangeRefused { .. }
            | ErrorKind::InstallationListingRefused { .. }
            | ErrorKind::GrantUnreadable
            | ErrorKind::InstallationUnresolved { .. }
            | ErrorKind::InstallationHeldElsewhere
            | ErrorKind::McpServerNotFound
            | ErrorKind::McpSlugTaken
            | ErrorKind::McpUrlInvalid
            | ErrorKind::McpSecretNotFound
            | ErrorKind::McpProbeFailed { .. }
            | ErrorKind::McpVersionConflict
            | ErrorKind::McpInvalidInput { .. }
            | ErrorKind::McpCredentialScopeRequired => false,
        }
    }

    /// The code and the sentence, decided together — see the module note.
    fn answer(&self) -> (ErrorCode, &'static str) {
        match self.kind() {
            ErrorKind::Datastore { .. } => (
                error_code::INTERNAL_DB_UNAVAILABLE,
                detail::DATABASE_UNAVAILABLE,
            ),
            ErrorKind::Query { source, .. } => afd_db::error::query_answer(
                source,
                error_code::INTERNAL_DB_QUERY,
                detail::DATABASE_UNAVAILABLE,
                detail::DATABASE_ERROR,
            ),
            ErrorKind::VendorUnreachable { .. } => {
                (error_code::APP_VENDOR_DEADLINE, detail::VENDOR_UNREACHABLE)
            }
            ErrorKind::ExchangeRefused { .. } | ErrorKind::GrantUnreadable => (
                error_code::APP_OAUTH_EXCHANGE_FAILED,
                detail::EXCHANGE_FAILED,
            ),
            ErrorKind::InstallationListingRefused { .. } => (
                error_code::APP_INSTALLATION_LISTING_FAILED,
                detail::INSTALLATION_LISTING_FAILED,
            ),
            ErrorKind::InstallationUnresolved { .. } | ErrorKind::InstallationHeldElsewhere => (
                error_code::APP_INSTALLATION_OWNERSHIP,
                detail::INSTALLATION_OWNERSHIP,
            ),
            // A Disconnect the vault refused because a model entry still names
            // the credential: the caller's to correct, so it answers the
            // vault's own conflict rather than an operation failure.
            ErrorKind::Vault { .. } if self.is_still_referenced() => (
                error_code::SECRET_REFERENCED_BY_MODEL_ENTRIES,
                detail::GRANT_STILL_REFERENCED,
            ),
            ErrorKind::Vault { .. }
            | ErrorKind::Entropy { .. }
            | ErrorKind::IdentifierShape { .. }
            | ErrorKind::HandleUnserializable { .. } => (
                error_code::INTERNAL_OPERATION_FAILED,
                detail::OPERATION_FAILED,
            ),
            ErrorKind::McpServerNotFound => (
                error_code::MCP_SERVER_NOT_FOUND,
                detail::MCP_SERVER_NOT_FOUND,
            ),
            ErrorKind::McpSlugTaken => (error_code::MCP_SLUG_TAKEN, detail::MCP_SLUG_TAKEN),
            ErrorKind::McpUrlInvalid => (error_code::MCP_URL_INVALID, detail::MCP_URL_INVALID),
            ErrorKind::McpSecretNotFound => (
                error_code::MCP_SECRET_NOT_FOUND,
                detail::MCP_VAULT_ENTRY_NOT_FOUND,
            ),
            // Each names what the probe met: a fixed sentence, never the
            // server's own words.
            ErrorKind::McpProbeFailed { reason } => (error_code::MCP_PROBE_FAILED, reason),
            ErrorKind::McpVersionConflict => {
                (error_code::FLEET_STALE, detail::MCP_VERSION_CONFLICT)
            }
            // Each names the field to change.
            ErrorKind::McpInvalidInput { reason } => (error_code::INVALID_REQUEST, reason),
            ErrorKind::McpCredentialScopeRequired => (
                error_code::AUTH_INSUFFICIENT_SCOPE,
                detail::MCP_CREDENTIAL_SCOPE_REQUIRED,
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
}
