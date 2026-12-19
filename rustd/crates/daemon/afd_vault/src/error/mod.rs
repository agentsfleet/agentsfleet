//! The one error type this crate returns, and what each failure tells a caller.

use af_core::error_code::{self, ErrorCode};
use af_secrets::sign_in::Refusal as SignInRefusal;

pub mod detail;
mod raise;

pub(crate) use self::raise::{query, still_referenced};

/// A delete refused because model registry entries still reference the secret.
#[cfg(feature = "test-util")]
#[must_use]
pub fn still_referenced_sample() -> Error {
    still_referenced()
}

/// A write refused because another `custom_secret` already holds the host.
#[cfg(feature = "test-util")]
#[must_use]
pub fn host_taken_sample() -> Error {
    Error::from(ErrorKind::HostTaken)
}

/// The result every fallible function in this crate returns.
pub type Result<T, E = Error> = core::result::Result<T, E>;

af_core::error_shell!(
    /// A vault failure, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

/// What actually went wrong. Crate-visible so a raise site can name the variant.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    #[error("the datastore backing the vault would not answer")]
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

    #[error("an envelope could not be sealed or opened")]
    Crypto {
        #[source]
        source: af_crypto::error::Error,
    },

    #[error("an identifier could not be minted from the current instant")]
    Mint {
        #[source]
        source: af_core::error::Error,
    },

    #[error("a secret name must be 1 to 64 lowercase letters, digits or `-`")]
    NameInvalid,

    #[error("a stored secret must be a non-empty JSON object")]
    DataInvalid,

    #[error("the stringified secret is past the bound a row may hold")]
    DataTooLarge,

    #[error("this workspace holds no secret under that name")]
    NotFound,

    #[error("this workspace already holds a secret under that name")]
    NameTaken,

    #[error("another secret in this workspace already signs in to that host")]
    HostTaken,

    #[error("model registry entries still reference this secret")]
    StillReferenced,

    #[error("a custom_secret body failed sign-in validation")]
    SignInInvalid(SignInRefusal),

    #[error("provider_key requires a non-empty string provider field")]
    ProviderRequired,

    #[error("openai-compatible must use kind custom_endpoint")]
    ProviderMustBeCustomEndpoint,

    #[error("custom_endpoint requires provider openai-compatible")]
    CustomEndpointProviderRequired,

    #[error("custom_secret and platform_key must not carry a provider field")]
    ProviderNotAllowed,

    #[error("webhook_secret must be an object with only a non-empty webhook_secret string")]
    WebhookSecretInvalid,

    #[error("platform_key name is not in the closed platform list")]
    PlatformNameInvalid,

    #[error("secret kind does not match the stored row")]
    KindMismatch,

    #[error("stored secret kind is unrecognized by this daemon")]
    Unplaceable,
}

impl Error {
    /// The code and the sentence, decided together.
    const fn answer(&self) -> (ErrorCode, &'static str) {
        match self.inner.kind {
            ErrorKind::Datastore { .. } => (
                error_code::INTERNAL_DB_UNAVAILABLE,
                detail::DATABASE_UNAVAILABLE,
            ),
            ErrorKind::Query { .. } | ErrorKind::Mint { .. } => {
                (error_code::INTERNAL_DB_QUERY, detail::DATABASE_ERROR)
            }
            ErrorKind::Crypto { .. } => (
                error_code::INTERNAL_OPERATION_FAILED,
                detail::OPERATION_FAILED,
            ),
            ErrorKind::NameInvalid => (error_code::INVALID_REQUEST, detail::NAME_REQUIRED),
            ErrorKind::DataInvalid => (error_code::VAULT_DATA_INVALID, detail::DATA_REQUIRED),
            ErrorKind::DataTooLarge => (error_code::VAULT_DATA_TOO_LARGE, detail::DATA_TOO_LARGE),
            ErrorKind::NotFound => (error_code::SECRET_NOT_FOUND, detail::NOT_FOUND),
            ErrorKind::NameTaken => (error_code::SECRET_NAME_TAKEN, detail::NAME_TAKEN),
            ErrorKind::HostTaken => (error_code::SECRET_HOST_TAKEN, detail::HOST_TAKEN),
            ErrorKind::StillReferenced => (
                error_code::SECRET_REFERENCED_BY_MODEL_ENTRIES,
                detail::STILL_REFERENCED,
            ),
            ErrorKind::SignInInvalid(refusal) => (error_code::VAULT_DATA_INVALID, refusal.detail()),
            ErrorKind::ProviderRequired => {
                (error_code::VAULT_DATA_INVALID, detail::PROVIDER_REQUIRED)
            }
            ErrorKind::ProviderMustBeCustomEndpoint => (
                error_code::VAULT_DATA_INVALID,
                detail::PROVIDER_MUST_BE_CUSTOM_ENDPOINT,
            ),
            ErrorKind::CustomEndpointProviderRequired => (
                error_code::VAULT_DATA_INVALID,
                detail::CUSTOM_ENDPOINT_PROVIDER_REQUIRED,
            ),
            ErrorKind::ProviderNotAllowed => {
                (error_code::VAULT_DATA_INVALID, detail::PROVIDER_NOT_ALLOWED)
            }
            ErrorKind::WebhookSecretInvalid => (
                error_code::VAULT_DATA_INVALID,
                detail::WEBHOOK_SECRET_INVALID,
            ),
            ErrorKind::PlatformNameInvalid => {
                (error_code::INVALID_REQUEST, detail::PLATFORM_NAME_INVALID)
            }
            ErrorKind::KindMismatch => (error_code::VAULT_DATA_INVALID, detail::KIND_MISMATCH),
            ErrorKind::Unplaceable => (error_code::VAULT_DATA_INVALID, detail::UNPLACEABLE),
        }
    }

    /// The registry code this failure answers with.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        self.answer().0
    }

    /// The sentence the caller is told.
    #[must_use]
    pub const fn detail(&self) -> &'static str {
        self.answer().1
    }

    /// Whether the datastore behind this crate could not be reached.
    #[must_use]
    pub const fn is_datastore_unavailable(&self) -> bool {
        matches!(self.inner.kind, ErrorKind::Datastore { .. })
    }

    /// Whether reading again could succeed: the datastore would not answer, or a
    /// statement failed in flight.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(
            self.inner.kind,
            ErrorKind::Datastore { .. } | ErrorKind::Query { .. }
        )
    }

    /// Whether this delete failed because model registry entries still reference
    /// the secret (`fk_tenant_models_secret`, SQLSTATE `23503`).
    #[must_use]
    pub const fn is_still_referenced(&self) -> bool {
        matches!(self.inner.kind, ErrorKind::StillReferenced)
    }

    /// Whether this write failed because another secret already holds the host
    /// (`uq_secrets_workspace_id_meta_host`, SQLSTATE `23505`).
    #[must_use]
    pub const fn is_host_taken(&self) -> bool {
        matches!(self.inner.kind, ErrorKind::HostTaken)
    }

    /// Whether this write failed because the row's stored kind did not match.
    #[must_use]
    pub const fn is_kind_mismatch(&self) -> bool {
        matches!(self.inner.kind, ErrorKind::KindMismatch)
    }
}

#[cfg(test)]
mod tests;
