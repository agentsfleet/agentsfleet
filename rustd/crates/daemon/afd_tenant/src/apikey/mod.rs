//! Domain vocabulary for provider-owned (`ak_...`) API keys.
//!
//! Postgres stores zero API-key hashes. This module owns only the pure domain
//! types — validated names/ids, deactivation intent, sort order, cursor
//! pagination, and one-time reveal wrappers — so concrete provider adapters
//! (such as Clerk in `afd_identity`) and test doubles share one contract.

mod name;
mod sort;
mod store;
mod view;

use std::fmt;

use af_crypto::secret::SecretString;
use afd_auth::principal::Subject;
use jiff::Timestamp;

pub use self::name::{Deactivation, KeyId, KeyName};
pub use self::sort::ApiKeySort;
pub use self::store::PostgresApiKeys;
pub use self::view::{KeyRow, Listing};

/// What minting one provider API key needs.
#[derive(Debug, Clone, Copy)]
pub struct MintRequest<'a> {
    /// The identity-provider subject who owns the key.
    pub subject: &'a Subject,
    /// What it is called, already validated.
    pub name: KeyName<'a>,
}

/// A newly created API key and the one view of its plaintext secret.
pub struct Revealed {
    /// The provider's opaque key identifier.
    pub id: String,
    /// What it is called.
    pub name: String,
    /// The plaintext secret, zeroed when dropped.
    pub credential: SecretString,
    /// When it was created.
    pub created_at: Timestamp,
}

impl fmt::Debug for Revealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Revealed")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("credential", &"<redacted>")
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// A key that this call revoked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revoked {
    /// The provider's opaque key identifier.
    pub id: String,
    /// When it stopped working.
    pub revoked_at: Timestamp,
}

#[cfg(test)]
mod tests;
