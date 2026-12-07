//! Sign-in, sessions and tokens.

use garde::Validate;
use serde::Deserialize;

use super::{DAY_MINUTES, HOUR, MINUTE, SECOND, whole};

/// One day: no sign-in lifetime may outlast it.
const DAY_SECONDS: u32 = 86_400;

/// One day, in hours.
const DAY_HOURS: u32 = 24;

/// A call to the identity provider that takes longer than this has failed.
const IDENTITY_CALL_SECONDS_MAX: u32 = 60;

/// Wrong codes past this make a login code guessable.
const VERIFY_ATTEMPTS_MAX: u32 = 10;

/// Sign-in, sessions and tokens; each refuses a value that weakens sign-in.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AuthTuning {
    /// How long a CLI login session waits to be approved.
    #[garde(range(min = 1, max = DAY_SECONDS))]
    pub cli_login_ttl_seconds: u32,
    /// A login code reused within this is refused.
    #[garde(range(min = 1, max = DAY_SECONDS))]
    pub cli_login_code_replay_seconds: u32,
    /// Wrong codes allowed before a login session is closed.
    #[garde(range(min = 1, max = VERIFY_ATTEMPTS_MAX))]
    pub max_cli_login_code_attempts: u32,
    /// How long a connector sign-in link stays valid.
    #[garde(range(min = 1, max = DAY_MINUTES))]
    pub oauth_state_ttl_minutes: u32,
    /// How long a call to the identity provider may take.
    #[garde(range(min = 1, max = IDENTITY_CALL_SECONDS_MAX))]
    pub identity_timeout_seconds: u32,
    /// How long fetching the identity provider's signing keys may take.
    #[garde(range(min = 1, max = IDENTITY_CALL_SECONDS_MAX))]
    pub jwks_fetch_timeout_seconds: u32,
    /// How long signing keys are trusted before refetching.
    #[garde(range(min = 1, max = DAY_HOURS))]
    pub jwks_cache_hours: u32,
    /// Keys still accepted this long after a failed refetch.
    #[garde(range(min = 1, max = DAY_MINUTES))]
    pub jwks_stale_grace_minutes: u32,
    /// Signing keys are refetched no more often than this.
    #[garde(range(min = 1, max = DAY_SECONDS))]
    pub jwks_min_refresh_seconds: u32,
    /// How long fetched OIDC user capability claims are cached fresh.
    #[garde(range(min = 1, max = self.capability_stale_grace_minutes.saturating_mul(60)))]
    pub capability_cache_ttl_seconds: u32,
    /// How long stale user capability claims are served during provider outages.
    #[garde(range(min = 1, max = DAY_MINUTES))]
    pub capability_stale_grace_minutes: u32,
    /// Maximum distinct subjects held in the OIDC user capability cache.
    #[garde(range(min = 1))]
    pub capability_cache_count: u64,
    /// Pending team invitation lifetime, in days.
    #[garde(range(min = 1, max = 365))]
    pub invite_ttl_days: u32,
}

impl Default for AuthTuning {
    fn default() -> Self {
        let sessions = afd_tenant::session::SessionPolicy::default();
        let identity = crate::identity::Timing::default();
        Self {
            cli_login_ttl_seconds: whole(sessions.ttl, SECOND),
            cli_login_code_replay_seconds: whole(sessions.replay_window, SECOND),
            max_cli_login_code_attempts: u32::from(sessions.max_verify_attempts),
            oauth_state_ttl_minutes: whole(afd_connector::Timing::default().state_ttl, MINUTE),
            identity_timeout_seconds: whole(identity.provider_timeout, SECOND),
            jwks_fetch_timeout_seconds: whole(identity.key_set_timeout, SECOND),
            jwks_cache_hours: whole(identity.key_set_ttl, HOUR),
            jwks_stale_grace_minutes: whole(identity.key_set_stale_grace, MINUTE),
            jwks_min_refresh_seconds: whole(identity.key_set_refresh_min_interval, SECOND),
            capability_cache_ttl_seconds: whole(identity.capability_ttl, SECOND),
            capability_stale_grace_minutes: whole(identity.capability_stale_grace, MINUTE),
            capability_cache_count: identity.capability_cache_count,
            invite_ttl_days: u32::try_from(afd_tenant::team::invitation::INVITE_VALID_DAYS)
                .unwrap_or(7),
        }
    }
}

impl AuthTuning {
    /// The device-login store's lifetimes and wrong-code allowance.
    pub(crate) fn sessions(&self) -> afd_tenant::session::SessionPolicy {
        afd_tenant::session::SessionPolicy {
            ttl: crate::config::settings::secs(self.cli_login_ttl_seconds),
            replay_window: crate::config::settings::secs(self.cli_login_code_replay_seconds),
            // Garde holds this at or below `VERIFY_ATTEMPTS_MAX`.
            max_verify_attempts: u8::try_from(self.max_cli_login_code_attempts).unwrap_or(u8::MAX),
        }
    }
}
