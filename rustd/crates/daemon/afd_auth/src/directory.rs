//! Turning a runner credential or provider subject into the Postgres row it names.
//!
//! The seam exists because the routing decision must be provable without a
//! network or a database. This crate reaches that wall by construction:
//! `afd_auth` does not list `sqlx` and so cannot name it.
//!
//! The Postgres implementation lives with the host, in
//! `afd_state::credentials`. What ships here is the trait, the runner record it
//! returns, and — under `test-util` — an in-memory directory that proves every
//! branch.

use af_core::id::Uuid7;

use crate::credential::Presented;
use crate::error::Unavailable;
use crate::principal::Subject;
use crate::verifier::VerifiedProfile;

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
/// buys an attacker nothing short of a preimage. The spec sentence "all hash
/// compares timing-safe" is imprecise about which mechanism is doing the work;
/// this note is the precise version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest(Box<str>);

/// Bytes in a SHA-256 digest.
const DIGEST_BYTES: usize = 32;
/// Characters in its lower-case hexadecimal rendering.
pub const DIGEST_HEX_LEN: usize = DIGEST_BYTES * 2;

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
    ///
    /// Splitting this out rather than making the minter construct a
    /// `Presented` it does not need also avoids an unreachable blank-check
    /// branch at every mint site, which would be dead code this workspace
    /// measures.
    #[must_use]
    pub fn of_minted(raw: &str) -> Self {
        // The workspace's one plain SHA-256: lower-case hex, which is what
        // every credential column stores and what Postgres's own
        // `encode(sha256(..), 'hex')` renders for the same bytes.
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

/// Whether the row a credential names is still usable.
///
/// A row is RETURNED rather than filtered out when it is dead, so a revoked
/// credential can answer its own code instead of being indistinguishable from
/// one that never existed. That distinction is the difference between telling a
/// terminal "stop retrying this" and letting it retry forever.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    /// The row is active and the credential may be honoured.
    Live,
    /// The row exists and has been revoked or deleted.
    Revoked,
    /// A runner an operator cordoned or drained: refused until the operator
    /// lifts it, so the runner keeps retrying rather than stopping.
    Paused,
}

/// A runner row resolved by token digest from `runner.runners`.
///
/// No tenant field, because a runner holds no tenant authority: secret
/// delivery to a runner is placement, not a standing grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerRecord {
    /// The `runner.runners` row the credential proved.
    pub runner: Uuid7,
    /// The row's reconciled verdict, read in the same statement as the
    /// token hash so the run gate never re-reads the row.
    pub degraded: bool,
    /// Whether the row is still usable.
    pub live: Liveness,
}

/// Resolves runner token digests and identity-provider subjects against Postgres.
///
/// # Errors
/// [`Unavailable`] when the datastore could not answer — never for a credential
/// or subject that simply matches nothing, which is `Ok(None)`. Collapsing the
/// two would report a Postgres outage as an authentication rejection, and the
/// runner client counts rejections toward a self-termination ceiling.
pub trait CredentialDirectory: Send + Sync + std::fmt::Debug {
    /// Resolves a runner credential digest against `runner.runners`.
    ///
    /// # Errors
    /// [`Unavailable`] when the datastore could not answer.
    fn resolve_runner(
        &self,
        digest: &Digest,
    ) -> impl Future<Output = Result<Option<RunnerRecord>, Unavailable>> + Send;

    /// Resolves an identity-provider `subject` (`oidc_subject`) to its home
    /// tenant in `identity.users`.
    ///
    /// Returns `Ok(None)` when no active user row matches (e.g. unprovisioned
    /// or deleted user), causing authentication to fail closed.
    ///
    /// # Errors
    /// [`Unavailable`] when the datastore could not answer.
    fn resolve_subject(
        &self,
        subject: &Subject,
    ) -> impl Future<Output = Result<Option<Uuid7>, Unavailable>> + Send;

    /// Resolves `subject` to its home tenant, optionally bootstrapping a new
    /// self-hosted account from verified OIDC identity claims on first login.
    ///
    /// Hosted Clerk directories rely on the default implementation, which
    /// delegates straight to [`Self::resolve_subject`] without bootstrapping.
    ///
    /// # Errors
    /// [`Unavailable`] when the datastore or identity provider could not answer.
    fn resolve_or_bootstrap(
        &self,
        subject: &Subject,
        _profile: Option<&VerifiedProfile>,
        _presented: &Presented,
    ) -> impl Future<Output = Result<Option<Uuid7>, Unavailable>> + Send {
        self.resolve_subject(subject)
    }
}
