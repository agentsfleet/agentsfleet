//! Provider-agnostic identity backend trait and shared boot helpers.
//!
//! Adding a new identity provider (for example Logto, Better Auth, or ZITADEL)
//! means implementing [`IdentityBackend`] in a sibling `identity/<provider>/`
//! module and adding its [`IdentityProvider`](crate::preflight::IdentityProvider)
//! variant — no route guard or plane code changes.

use std::time::Duration;

use af_crypto::entropy::Entropy;
use afd_auth::verifier::VerifyError;
use afd_db::Db;
use afd_identity::{HttpKeySet, VerifierConfig};

use super::{ResolvedIdentity, Timing};
use crate::error::BootFailure;
use crate::preflight::IdentityConfig;

/// Boot-time inputs handed to an [`IdentityBackend`] when assembling its seams.
#[derive(Debug)]
pub struct IdentityBootContext<'a> {
    /// Validated identity provider configuration from preflight.
    pub identity: &'a IdentityConfig,
    /// Timeout and JWKS cache timing configuration.
    pub timing: Timing,
    /// Live API Postgres pool (for credentials, JIT bootstrap, or self-hosted API keys).
    pub database: &'a Db,
    /// Host entropy source for minting identifiers and self-hosted credentials.
    pub entropy: Entropy,
}

/// One identity provider plugin (Clerk, Rauthy, or any future OIDC backend).
pub trait IdentityBackend: Send + Sync {
    /// Builds all identity seams for this provider during daemon startup.
    ///
    /// # Errors
    /// Returns [`BootFailure::Identity`] if required boot-time discovery or
    /// signing-key priming fails.
    fn boot(
        &self,
        ctx: IdentityBootContext<'_>,
    ) -> impl Future<Output = Result<ResolvedIdentity, BootFailure>> + Send;
}

/// Builds the shared OIDC JWT verifier configuration from preflight settings.
pub(super) fn verifier_config(identity: &IdentityConfig, timing: Timing) -> VerifierConfig {
    let mut config = VerifierConfig::new(identity.issuer.clone(), identity.audience.clone())
        .with_client_id(identity.client_id.clone())
        .with_mcp_resource(identity.mcp.as_ref().map(|mcp| mcp.resource().into()));
    config.ttl = timing.key_set_ttl;
    config.stale_grace = timing.key_set_stale_grace;
    config.refresh_min_interval = timing.key_set_refresh_min_interval;
    config
}

/// Builds an [`HttpKeySet`] honoring the deployment's explicit identity transport.
pub(super) fn build_key_set(
    identity: &IdentityConfig,
    url: String,
    timeout: Duration,
) -> Result<HttpKeySet, VerifyError> {
    HttpKeySet::new(url, timeout, &identity.transport)
}

/// Emits a structured warning when an optional provider seam degrades fail-closed.
pub(super) fn log_seam_unavailable(event: &'static str, detail: &'static str) {
    let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
    let message = format_args!("{detail}");
    tracing::error!(message, error_code, event);
}
