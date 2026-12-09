//! The daemon's numeric settings, one section per system.
//!
//! Each default is the value the code ran with before the setting existed.
//! Every count, size and timeout refuses zero; a pair whose order matters
//! refuses its wrong order; `[auth]` refuses values that would weaken sign-in.

mod auth;
mod connectors;
mod runtime;
mod tasks;

use std::time::Duration;

pub(crate) use auth::AuthTuning;
pub(crate) use connectors::{
    CredentialsTuning, GithubTuning, MailTuning, SchedulesTuning, SlackTuning,
};
pub(crate) use runtime::{ApiTuning, BillingTuning, ContextTuning, RunnersTuning, TurnsTuning};
pub(crate) use tasks::{DurableTasksTuning, FleetCreateTuning};

const MILLISECOND: Duration = Duration::from_millis(1);
const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);
const DAY: Duration = af_core::timing::DAY;

/// Whole `unit`s in a compiled default; every default is far below
/// `u32::MAX` of them.
fn whole(duration: Duration, unit: Duration) -> u32 {
    u32::try_from(duration.as_millis() / unit.as_millis()).unwrap_or(u32::MAX)
}

/// A compiled default count as a key's `u32`; every one is far below
/// `u32::MAX`.
fn count(value: impl TryInto<u32>) -> u32 {
    value.try_into().unwrap_or(u32::MAX)
}

/// One day, in minutes.
const DAY_MINUTES: u32 = 1_440;

/// What the plane reads: every section above, checked, plus the keys of the
/// sections that predate them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tuning {
    pub server: ServerTimes,
    pub api: ApiTuning,
    pub runners: RunnersTuning,
    pub turns: TurnsTuning,
    pub context: ContextTuning,
    pub billing: BillingTuning,
    pub tasks: DurableTasksTuning,
    pub fleet_create: FleetCreateTuning,
    pub save_ceilings: afd_fleet::run::save_ceilings::SaveCeilings,
    pub auth: AuthTuning,
    pub credentials: CredentialsTuning,
    pub github: GithubTuning,
    pub slack: SlackTuning,
    pub mail: MailTuning,
    pub metrics: MetricTuning,
    pub wake: afd_bus::wake::QueueBounds,
}

/// `[server]`'s timing, fan-out and body keys.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ServerTimes {
    pub drain_timeout: Duration,
    pub task_join_timeout: Duration,
    pub max_live_activity_notices: usize,
    /// Largest request body a route reads, in bytes.
    pub max_request_body: usize,
    /// How long a client gets to send a request's head, and then its body.
    pub read_timeout: Duration,
}

impl Default for ServerTimes {
    fn default() -> Self {
        Self::from(&super::settings::Server::default())
    }
}

impl From<&super::settings::Server> for ServerTimes {
    fn from(server: &super::settings::Server) -> Self {
        Self {
            drain_timeout: super::settings::secs(server.drain_timeout_seconds),
            task_join_timeout: super::settings::secs(server.background_task_join_timeout_seconds),
            max_live_activity_notices: server.max_live_activity_notices,
            max_request_body: server
                .max_request_body_mib
                .saturating_mul(afd_http::body::MIB),
            read_timeout: super::settings::secs(server.read_timeout_seconds),
        }
    }
}

/// `[telemetry]`'s metric-table keys.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MetricTuning {
    pub max_metric_series: usize,
    pub metric_max_age: Duration,
}

impl Default for MetricTuning {
    fn default() -> Self {
        Self::from(&super::settings::Telemetry::default())
    }
}

impl From<&super::settings::Telemetry> for MetricTuning {
    fn from(telemetry: &super::settings::Telemetry) -> Self {
        Self {
            max_metric_series: telemetry.max_metric_series,
            metric_max_age: super::settings::secs(telemetry.metric_max_age_seconds),
        }
    }
}

impl From<&super::settings::ConfigToml> for Tuning {
    fn from(settings: &super::settings::ConfigToml) -> Self {
        Self {
            server: ServerTimes::from(&settings.server),
            api: settings.api,
            runners: settings.runners,
            turns: settings.turns,
            context: settings.context,
            billing: settings.billing,
            tasks: settings.durable_tasks.clone(),
            fleet_create: settings.fleet.create,
            save_ceilings: afd_fleet::run::save_ceilings::SaveCeilings {
                turn: settings.checkpoint.turn_save_ceiling_bytes,
                task_base: settings.checkpoint.task_base_save_ceiling_bytes,
                task_increment: settings.checkpoint.task_increment_save_ceiling_bytes,
            },
            auth: settings.auth,
            credentials: settings.credentials,
            github: settings.connectors.github,
            slack: settings.connectors.slack,
            mail: settings.connectors.mail,
            metrics: MetricTuning::from(&settings.telemetry),
            wake: afd_bus::wake::QueueBounds {
                default: settings.nats.default_wake_queue_size,
                max: settings.nats.max_wake_queue_size,
            },
        }
    }
}

impl Tuning {
    /// The credential broker's token lifetimes and cache size.
    pub(crate) fn minting(&self) -> crate::credentials::Minting {
        crate::credentials::Minting {
            lifetimes: afd_credential::credential::Lifetimes {
                assumed_access: super::settings::mins(self.credentials.assumed_token_ttl_minutes),
                installation_token: super::settings::mins(
                    self.github.installation_token_ttl_minutes,
                ),
            },
            cached_tokens: self.credentials.token_cache_count,
        }
    }
}

/// A configured count of seconds as a duration.
pub(crate) fn seconds(value: u32) -> Duration {
    super::settings::secs(value)
}

/// A configured count of minutes as a duration.
pub(crate) fn minutes(value: u32) -> Duration {
    super::settings::mins(value)
}

impl Tuning {
    /// The Slack poster's post and already-answered deadlines.
    pub(crate) fn slack_deadlines(&self) -> afd_outbound::SlackDeadlines {
        afd_outbound::SlackDeadlines {
            post: seconds(self.slack.post_timeout_seconds),
            answer_check: seconds(self.slack.answer_check_timeout_seconds),
        }
    }

    /// The connect flow's state lifetime and Slack thread-read bound.
    pub(crate) fn connect(&self) -> afd_connector::Timing {
        afd_connector::Timing {
            state_ttl: minutes(self.auth.oauth_state_ttl_minutes),
            slack_read: Duration::from_millis(u64::from(self.slack.thread_read_timeout_ms)),
        }
    }
}

impl Tuning {
    /// The identity provider's call timeouts and signing-key lifetimes.
    pub(crate) fn identity(&self) -> crate::identity::Timing {
        crate::identity::Timing {
            provider_timeout: seconds(self.auth.identity_timeout_seconds),
            key_set_timeout: seconds(self.auth.jwks_fetch_timeout_seconds),
            key_set_ttl: minutes(self.auth.jwks_cache_hours).saturating_mul(60),
            key_set_stale_grace: minutes(self.auth.jwks_stale_grace_minutes),
            key_set_refresh_min_interval: seconds(self.auth.jwks_min_refresh_seconds),
        }
    }
}

impl Tuning {
    /// The per-runner metric table's size and the catalogue snapshot's age.
    pub(crate) const fn metric_limits(&self) -> af_observability::producers::Limits {
        af_observability::producers::Limits {
            max_runner_series: self.metrics.max_metric_series,
            model_snapshot_max_age: self.metrics.metric_max_age,
        }
    }
}
