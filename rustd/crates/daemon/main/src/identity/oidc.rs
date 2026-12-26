//! Shared `OpenID` Connect timing, key-set, and verifier helpers across providers.

use std::time::Duration;

use afd_auth::verifier::VerifyError;
use afd_identity::{HttpKeySet, VerifierConfig};

use crate::preflight::IdentityConfig;

/// How long the provider has to answer a capability, metadata, or API-key call.
// limit: AU02
pub const PROVIDER_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the key-set endpoint has to answer.
// limit: AU02
pub const KEY_SET_TIMEOUT: Duration = Duration::from_secs(5);

/// How long calls to the identity provider may take, and how long its
/// signing keys are trusted.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// One capability read, metadata write, or API-key call.
    pub provider_timeout: Duration,
    /// One key-set fetch.
    pub key_set_timeout: Duration,
    /// How long a fetched key set is served without asking again.
    pub key_set_ttl: Duration,
    /// How long past that a set is still served after a failed refetch.
    pub key_set_stale_grace: Duration,
    /// The shortest gap between two key-set fetches.
    pub key_set_refresh_min_interval: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            provider_timeout: PROVIDER_TIMEOUT,
            key_set_timeout: KEY_SET_TIMEOUT,
            key_set_ttl: afd_identity::jwks::cache::DEFAULT_TTL,
            key_set_stale_grace: afd_identity::jwks::cache::STALE_GRACE,
            key_set_refresh_min_interval: afd_identity::jwks::cache::REFRESH_MIN_INTERVAL,
        }
    }
}

/// Builds the shared `OpenID` Connect JWT verifier configuration from preflight settings.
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

/// Emits a structured error when an optional provider seam degrades fail-closed.
pub(super) fn log_seam_unavailable(event: &'static str, detail: &'static str) {
    let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
    let message = format_args!("{detail}");
    tracing::error!(message, error_code, event);
}
