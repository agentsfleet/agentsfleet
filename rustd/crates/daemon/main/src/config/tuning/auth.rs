//! Sign-in and token-verification tuning.

use garde::Validate;
use serde::Deserialize;

use super::{HOUR, MINUTE, SECOND, whole};

/// Sign-in and token-verification timeouts.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AuthTuning {
    /// How long a connector sign-in link stays valid.
    #[garde(range(min = 1))]
    pub oauth_state_ttl_minutes: u32,
    /// How long a call to the identity provider may take.
    #[garde(range(min = 1))]
    pub identity_timeout_seconds: u32,
    /// How long fetching the identity provider's signing keys may take.
    #[garde(range(min = 1))]
    pub jwks_fetch_timeout_seconds: u32,
    /// How long signing keys are trusted before refetching.
    #[garde(range(min = 1))]
    pub jwks_cache_hours: u32,
    /// Keys still accepted this long after a failed refetch.
    #[garde(range(min = 1))]
    pub jwks_stale_grace_minutes: u32,
    /// Signing keys are refetched no more often than this.
    #[garde(range(min = 1))]
    pub jwks_min_refresh_seconds: u32,
}

impl Default for AuthTuning {
    fn default() -> Self {
        let identity = crate::identity::Timing::default();
        Self {
            oauth_state_ttl_minutes: whole(afd_connector::Timing::default().state_ttl, MINUTE),
            identity_timeout_seconds: whole(identity.provider_timeout, SECOND),
            jwks_fetch_timeout_seconds: whole(identity.key_set_timeout, SECOND),
            jwks_cache_hours: whole(identity.key_set_ttl, HOUR),
            jwks_stale_grace_minutes: whole(identity.key_set_stale_grace, MINUTE),
            jwks_min_refresh_seconds: whole(identity.key_set_refresh_min_interval, SECOND),
        }
    }
}
