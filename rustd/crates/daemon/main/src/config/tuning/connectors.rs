//! Provider and connector credentials, and each connector's deadlines.

use garde::Validate;
use serde::Deserialize;

use super::{DAY_MINUTES, MILLISECOND, MINUTE, SECOND, whole};

/// One hour, the ceiling GitHub sets on an installation token.
const HOUR_MINUTES: u32 = 60;

/// Provider and connector credentials held by the daemon.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CredentialsTuning {
    /// Minted tokens kept in memory.
    #[garde(range(min = 1))]
    pub token_cache_count: u64,
    /// How long a platform model key is reused before re-reading the vault.
    #[garde(range(min = 1))]
    pub platform_key_cache_minutes: u32,
    /// Used when a provider's token states no expiry.
    #[garde(range(min = 1, max = DAY_MINUTES))]
    pub assumed_token_ttl_minutes: u32,
}

impl Default for CredentialsTuning {
    fn default() -> Self {
        Self {
            token_cache_count: afd_credential::credential::broker::MAX_CACHED_TOKENS,
            platform_key_cache_minutes: whole(
                afd_credential::provider::cache::PLATFORM_KEY_TTL,
                MINUTE,
            ),
            assumed_token_ttl_minutes: whole(
                afd_credential::credential::Lifetimes::default().assumed_access,
                MINUTE,
            ),
        }
    }
}

/// GitHub's app tokens.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct GithubTuning {
    /// How long a GitHub app token is used; GitHub's own maximum is 60.
    #[garde(range(min = 1, max = HOUR_MINUTES))]
    pub installation_token_ttl_minutes: u32,
}

impl Default for GithubTuning {
    fn default() -> Self {
        Self {
            installation_token_ttl_minutes: whole(
                afd_credential::credential::Lifetimes::default().installation_token,
                MINUTE,
            ),
        }
    }
}

/// Slack's calls.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SlackTuning {
    /// How long posting an answer to Slack may take.
    #[garde(range(min = 1))]
    pub post_timeout_seconds: u32,
    /// How long checking whether a thread was already answered may take.
    #[garde(range(min = 1))]
    pub answer_check_timeout_seconds: u32,
    /// How long reading a Slack thread may take.
    #[garde(range(min = 1))]
    pub thread_read_timeout_ms: u32,
}

impl Default for SlackTuning {
    fn default() -> Self {
        let deadlines = afd_outbound::SlackDeadlines::default();
        Self {
            post_timeout_seconds: whole(deadlines.post, SECOND),
            answer_check_timeout_seconds: whole(deadlines.answer_check, SECOND),
            thread_read_timeout_ms: whole(afd_connector::Timing::default().slack_read, MILLISECOND),
        }
    }
}

/// Invite email.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct MailTuning {
    /// How long sending one email may take.
    #[garde(range(min = 1))]
    pub send_timeout_seconds: u32,
}

impl Default for MailTuning {
    fn default() -> Self {
        Self {
            send_timeout_seconds: whole(afd_mail::MAIL_SEND_DEADLINE, SECOND),
        }
    }
}

/// Fleet schedules (`[schedules]`).
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SchedulesTuning {
    /// Maximum fleet-authored schedules (`source = 'fleet'`) per fleet.
    #[garde(range(min = 1, max = afd_cron::ScheduleCaps::MAX_BOUND))]
    pub max_fleet_authored_per_fleet: u32,
    /// Maximum total schedules (`api` + `fleet`) per fleet.
    #[garde(range(min = 1, max = afd_cron::ScheduleCaps::MAX_BOUND))]
    pub max_total_per_fleet: u32,
}

impl Default for SchedulesTuning {
    fn default() -> Self {
        let caps = afd_cron::ScheduleCaps::default();
        Self {
            max_fleet_authored_per_fleet: caps.max_fleet_authored_per_fleet,
            max_total_per_fleet: caps.max_total_per_fleet,
        }
    }
}

impl SchedulesTuning {
    /// Returns validated per-fleet schedule caps, or `None` when
    /// `max_fleet_authored_per_fleet > max_total_per_fleet`.
    pub(crate) const fn caps(&self) -> Option<afd_cron::ScheduleCaps> {
        afd_cron::ScheduleCaps::new(self.max_fleet_authored_per_fleet, self.max_total_per_fleet)
    }
}
