//! Provider and connector credentials, and each connector's deadlines.

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

use super::{DAY_MINUTES, MILLISECOND, MINUTE, SECOND, count, seconds, whole};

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
    /// Maximum platform model keys kept in memory.
    #[garde(range(min = 1))]
    pub platform_key_cache_count: u64,
    /// Used when a provider's token states no expiry.
    #[garde(range(min = 1, max = DAY_MINUTES))]
    pub assumed_token_ttl_minutes: u32,
    /// Per-call HTTP timeout for vendor token exchanges, in seconds.
    #[garde(range(min = 1))]
    pub exchange_timeout_seconds: u32,
    /// Pre-expiry refresh safety margin for cached upstream connector tokens.
    #[garde(range(min = 1))]
    pub token_expiry_skew_seconds: u32,
}

impl Default for CredentialsTuning {
    fn default() -> Self {
        Self {
            token_cache_count: afd_credential::credential::broker::MAX_CACHED_TOKENS,
            platform_key_cache_minutes: whole(
                afd_credential::provider::cache::PLATFORM_KEY_TTL,
                MINUTE,
            ),
            platform_key_cache_count: afd_credential::provider::cache::PLATFORM_KEY_ENTRIES,
            assumed_token_ttl_minutes: whole(
                afd_credential::credential::Lifetimes::default().assumed_access,
                MINUTE,
            ),
            exchange_timeout_seconds: whole(crate::credentials::EXCHANGE_TIMEOUT, SECOND),
            token_expiry_skew_seconds: whole(
                afd_credential::credential::broker::EXPIRY_SKEW,
                SECOND,
            ),
        }
    }
}

/// GitHub's app tokens and durable-task API bounds.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct GithubTuning {
    /// How long a GitHub app token is used; GitHub's own maximum is 60.
    #[garde(range(min = 1, max = HOUR_MINUTES))]
    pub installation_token_ttl_minutes: u32,
    /// Per-request timeout for durable-task GitHub REST calls, in seconds.
    #[garde(range(min = 1))]
    pub api_timeout_seconds: u32,
    /// Fallback cooldown on rate-limited GitHub responses without reset headers.
    #[garde(range(min = 1))]
    pub rate_limit_fallback_cooldown_seconds: u32,
    /// Maximum GitHub REST response body bytes streamed into memory.
    #[garde(range(min = 1))]
    pub max_response_bytes: usize,
}

impl Default for GithubTuning {
    fn default() -> Self {
        let http = afd_fleet::durable_task::GithubHttpLimits::default();
        Self {
            installation_token_ttl_minutes: whole(
                afd_credential::credential::Lifetimes::default().installation_token,
                MINUTE,
            ),
            api_timeout_seconds: whole(http.api_timeout, SECOND),
            rate_limit_fallback_cooldown_seconds: whole(http.rate_limit_fallback_cooldown, SECOND),
            max_response_bytes: http.max_response_bytes,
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
    /// Lookback window scanning Slack thread replies for already-posted answers.
    #[garde(range(min = 1))]
    pub clock_skew_seconds: u32,
}

impl Default for SlackTuning {
    fn default() -> Self {
        let deadlines = afd_outbound::SlackDeadlines::default();
        Self {
            post_timeout_seconds: whole(deadlines.post, SECOND),
            answer_check_timeout_seconds: whole(deadlines.answer_check, SECOND),
            thread_read_timeout_ms: whole(afd_connector::Timing::default().slack_read, MILLISECOND),
            clock_skew_seconds: whole(deadlines.clock_skew, SECOND),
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

/// Fleet schedules.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct QstashTuning {
    /// How long one call to `QStash` may take.
    #[garde(range(min = 1))]
    pub attempt_timeout_ms: u32,
    /// Total time for a `QStash` call, retries included.
    #[garde(range(min = 1))]
    pub call_budget_seconds: u32,
    /// Tries per `QStash` call.
    #[garde(range(min = 1))]
    pub max_attempts: u32,
    /// Initial backoff between tries, in milliseconds.
    #[garde(range(min = 1, max = self.max_retry_delay_ms))]
    pub initial_backoff_ms: u32,
    /// Longest pause between tries.
    #[garde(range(min = 1))]
    pub max_retry_delay_ms: u32,
    /// Schedule sync fence lease duration, in seconds.
    #[garde(range(min = 1))]
    pub sync_fence_seconds: u32,
}

impl Default for QstashTuning {
    fn default() -> Self {
        Self {
            attempt_timeout_ms: whole(afd_cron::qstash::ATTEMPT_TIMEOUT, MILLISECOND),
            call_budget_seconds: whole(afd_cron::qstash::CALL_BUDGET, SECOND),
            max_attempts: count(afd_cron::qstash::ATTEMPTS),
            initial_backoff_ms: whole(afd_cron::qstash::FIRST_DELAY, MILLISECOND),
            max_retry_delay_ms: whole(afd_cron::qstash::MAX_DELAY, MILLISECOND),
            sync_fence_seconds: whole(afd_cron::SYNC_RUN, SECOND),
        }
    }
}

impl QstashTuning {
    /// The scheduler's retry policy, or `None` when it cannot end inside
    /// `call_budget_seconds` and `sync_fence_seconds`.
    pub(crate) fn policy(&self) -> Option<afd_cron::qstash::RetryPolicy> {
        afd_cron::qstash::RetryPolicy::new(
            usize::try_from(self.max_attempts).ok()?,
            Duration::from_millis(u64::from(self.attempt_timeout_ms)),
            Duration::from_millis(u64::from(self.initial_backoff_ms)),
            Duration::from_millis(u64::from(self.max_retry_delay_ms)),
            seconds(self.call_budget_seconds),
            seconds(self.sync_fence_seconds),
        )
    }
}

/// `[connectors.webhooks]`: inbound signed webhook timestamp freshness window.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct WebhooksTuning {
    /// Inbound webhook timestamp replay tolerance, in seconds.
    #[garde(range(min = 1))]
    pub max_drift_seconds: i64,
}

impl Default for WebhooksTuning {
    fn default() -> Self {
        Self {
            max_drift_seconds: afd_api_ingress::services::DEFAULT_WEBHOOK_MAX_DRIFT_SECONDS,
        }
    }
}
