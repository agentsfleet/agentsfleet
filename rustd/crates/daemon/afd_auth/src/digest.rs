//! Cryptographic digest of a presented or minted credential.
//!
//! Credentials stored in Postgres (`runner.runners`, `identity.api_keys`) hold
//! only this lower-case hexadecimal SHA-256 digest — never the plaintext secret.

use crate::credential::Presented;

/// Bytes in a SHA-256 digest.
const DIGEST_BYTES: usize = 32;

/// Characters in its lower-case hexadecimal rendering.
pub const DIGEST_HEX_LEN: usize = DIGEST_BYTES * 2;

/// The SHA-256 of a presented credential, lower-case hexadecimal.
///
/// The form every credential column stores, and the only form that leaves this
/// crate carrying anything derived from a secret. A digest is not itself
/// secret — that is the entire point of storing it instead of the value — so
/// unlike [`Presented`] it renders in full.
///
/// # Why comparison is delegated rather than made constant-time here
///
/// RULE CTM requires a constant-time compare for a secret compared IN PROCESS.
/// This one is not: it goes to Postgres as a bind parameter and is matched by
/// an indexed equality. That is safe for a different reason — the digest's
/// input is 256 bits of cryptographic entropy, so a timing oracle on the digest
/// buys an attacker nothing short of a preimage.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest(Box<str>);

impl Digest {
    /// Hashes a presented credential as SHA-256, lower-case hex.
    ///
    /// Over the WHOLE presented value, marker included — that is what
    /// [`Digest::of_minted`] stored when the credential was drawn, so the
    /// column holds that. Hashing the body alone would authenticate nothing.
    #[must_use]
    pub fn of(presented: &Presented) -> Self {
        Self::of_minted(presented.expose())
    }

    /// Hashes a credential this daemon just MINTED.
    ///
    /// A minted value has no `Authorization` header to parse and cannot be
    /// blank, so it never passes through [`Presented`] — but it MUST be hashed
    /// by the same code that hashes what the holder later presents, or the row
    /// stores a digest no lookup will ever match. Both paths therefore land
    /// here, and [`Digest::of`] is the thin wrapper.
    #[must_use]
    pub fn of_minted(raw: &str) -> Self {
        Self(af_core::etag::sha256_hex(raw.as_bytes()).into())
    }

    /// The digest as the lower-case hex a credential column stores.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
