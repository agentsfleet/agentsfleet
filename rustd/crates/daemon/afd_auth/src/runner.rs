//! Resolving a runner credential digest to its row in `runner.runners`.
//!
//! Kept separate from [`crate::account::AccountResolver`] so runner token
//! authentication never shares a seam with user-account resolution or
//! identity-provider provisioning.

use af_core::id::Uuid7;

use crate::digest::Digest;
use crate::error::Unavailable;

/// Whether the row a runner credential names is still usable.
///
/// A row is RETURNED rather than filtered out when it is dead, so a revoked
/// credential can answer its own code instead of being indistinguishable from
/// one that never existed.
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

/// Resolves runner token digests against `runner.runners`.
///
/// # Errors
/// [`Unavailable`] when the datastore could not answer — never for a digest
/// that simply matches nothing, which is `Ok(None)`. Collapsing the two would
/// report a Postgres outage as an authentication rejection, and the runner
/// client counts rejections toward a self-termination ceiling.
pub trait RunnerLookup: Send + Sync + std::fmt::Debug {
    /// Resolves a runner credential digest against `runner.runners`.
    ///
    /// # Errors
    /// [`Unavailable`] when the datastore could not answer.
    fn resolve_runner(
        &self,
        digest: &Digest,
    ) -> impl Future<Output = Result<Option<RunnerRecord>, Unavailable>> + Send;
}
