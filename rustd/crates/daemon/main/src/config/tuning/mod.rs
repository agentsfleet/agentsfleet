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
    CredentialsTuning, GithubTuning, MailTuning, QstashTuning, SlackTuning, WebhooksTuning,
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
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tuning {
    pub server: ServerTimes,
    pub api: ApiTuning,
    pub runners: RunnersTuning,
    pub listener: ListenerTuning,
    pub turns: TurnsTuning,
    pub context: ContextTuning,
    pub billing: BillingTuning,
    pub tasks: DurableTasksTuning,
    pub fleet_create: FleetCreateTuning,
    pub save_ceilings: afd_fleet::run::save_ceilings::SaveCeilings,
    pub checkpoint: CheckpointTuning,
    pub auth: AuthTuning,
    pub credentials: CredentialsTuning,
    pub github: GithubTuning,
    pub slack: SlackTuning,
    pub mail: MailTuning,
    pub webhooks: WebhooksTuning,
    pub qstash_sync_fence: Duration,
    pub outbound_limits: afd_outbound::OutboundLimits,
    pub metrics: MetricTuning,
    pub wake: afd_bus::wake::QueueBounds,
}

impl Default for Tuning {
    fn default() -> Self {
        Self::from(&super::settings::ConfigToml::default())
    }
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
    /// Largest HTTP request head buffer, in bytes.
    pub max_request_header_bytes: usize,
    /// `Retry-After` offset in seconds returned on 429 load-shed responses.
    pub shed_retry_after_seconds: i64,
    /// Timeout for `/readyz` Postgres acquire and bus connectivity probes.
    pub readyz_probe_timeout: Duration,
    /// Heartbeat interval on idle dashboard SSE streams.
    pub sse_keep_alive: Duration,
    /// Initial backoff when an SSE stream resubscribes to the bus.
    pub sse_resubscribe_min_backoff: Duration,
    /// Maximum backoff when an SSE stream resubscribes to the bus.
    pub sse_resubscribe_max_backoff: Duration,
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
            max_request_header_bytes: server.max_request_header_bytes,
            shed_retry_after_seconds: i64::from(server.shed_retry_after_seconds),
            readyz_probe_timeout: super::settings::secs(server.readyz_probe_timeout_seconds),
            sse_keep_alive: super::settings::secs(server.sse_keep_alive_seconds),
            sse_resubscribe_min_backoff: Duration::from_millis(u64::from(
                server.sse_resubscribe_min_backoff_ms,
            )),
            sse_resubscribe_max_backoff: super::settings::secs(
                server.sse_resubscribe_max_backoff_seconds,
            ),
        }
    }
}

/// `[runner.listener]` and `[runner.scheduling]` numeric bounds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ListenerTuning {
    pub max_connections: usize,
    pub quic_listen_backlog: usize,
    pub recovery_extra_pages_per_host: usize,
}

impl Default for ListenerTuning {
    fn default() -> Self {
        Self::from(&super::settings::Runner::default())
    }
}

impl From<&super::settings::Runner> for ListenerTuning {
    fn from(runner: &super::settings::Runner) -> Self {
        Self {
            max_connections: runner.listener.max_connections,
            quic_listen_backlog: runner.listener.quic_listen_backlog,
            recovery_extra_pages_per_host: runner.scheduling.recovery_extra_pages_per_host,
        }
    }
}

/// `[checkpoint]` storage, maintenance and verification bounds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CheckpointTuning {
    pub signing_concurrency: usize,
    pub request_timeout: Duration,
    pub http_client_timeout: Duration,
    pub maintenance_period: Duration,
    pub purge_concurrency: usize,
    pub max_tree_entries: usize,
}

impl Default for CheckpointTuning {
    fn default() -> Self {
        Self::from(&super::settings::Checkpoint::default())
    }
}

impl From<&super::settings::Checkpoint> for CheckpointTuning {
    fn from(checkpoint: &super::settings::Checkpoint) -> Self {
        Self {
            signing_concurrency: checkpoint.storage.signing_concurrency,
            request_timeout: super::settings::secs(checkpoint.storage.request_timeout_seconds),
            http_client_timeout: super::settings::secs(
                checkpoint.storage.http_client_timeout_seconds,
            ),
            maintenance_period: super::settings::secs(checkpoint.maintenance.period_seconds),
            purge_concurrency: checkpoint.maintenance.purge_concurrency,
            max_tree_entries: checkpoint.max_tree_entries,
        }
    }
}

/// `[telemetry]`'s metric-table keys.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MetricTuning {
    pub max_metric_series: usize,
    pub metric_max_age: Duration,
    pub max_sampled_models: u32,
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
            max_sampled_models: telemetry.max_sampled_models,
        }
    }
}

impl From<&super::settings::ConfigToml> for Tuning {
    fn from(settings: &super::settings::ConfigToml) -> Self {
        Self {
            server: ServerTimes::from(&settings.server),
            api: settings.api,
            runners: settings.runners,
            listener: ListenerTuning::from(&settings.runner),
            turns: settings.turns,
            context: settings.context,
            billing: settings.billing,
            tasks: settings.durable_tasks,
            fleet_create: settings.fleet.create,
            save_ceilings: afd_fleet::run::save_ceilings::SaveCeilings {
                turn: settings.checkpoint.turn_save_ceiling_bytes,
                task_base: settings.checkpoint.task_base_save_ceiling_bytes,
                task_increment: settings.checkpoint.task_increment_save_ceiling_bytes,
            },
            checkpoint: CheckpointTuning::from(&settings.checkpoint),
            auth: settings.auth,
            credentials: settings.credentials,
            github: settings.connectors.github,
            slack: settings.connectors.slack,
            mail: settings.connectors.mail,
            webhooks: settings.connectors.webhooks,
            qstash_sync_fence: super::settings::secs(settings.connectors.qstash.sync_fence_seconds),
            outbound_limits: afd_outbound::OutboundLimits {
                max_in_flight_deliveries: settings.outbound.max_in_flight_deliveries,
                lane_depth: settings.outbound.lane_depth,
                claim_ttl: super::settings::secs(settings.outbound.claims.ttl_seconds),
                claim_renew: super::settings::secs(settings.outbound.claims.renew_interval_seconds),
            },
            metrics: MetricTuning::from(&settings.telemetry),
            wake: afd_bus::wake::QueueBounds {
                default: settings.nats.default_wake_queue_size,
                max: settings.nats.max_wake_queue_size,
            },
        }
    }
}

impl Tuning {
    /// The credential broker's token lifetimes, cache size and expiry skew.
    pub(crate) fn minting(&self) -> crate::credentials::Minting {
        crate::credentials::Minting {
            lifetimes: afd_credential::credential::Lifetimes {
                assumed_access: super::settings::mins(self.credentials.assumed_token_ttl_minutes),
                installation_token: super::settings::mins(
                    self.github.installation_token_ttl_minutes,
                ),
            },
            cached_tokens: self.credentials.token_cache_count,
            expiry_skew: seconds(self.credentials.token_expiry_skew_seconds),
        }
    }

    /// The Slack poster's post, already-answered, and clock-skew deadlines.
    pub(crate) fn slack_deadlines(&self) -> afd_outbound::SlackDeadlines {
        afd_outbound::SlackDeadlines {
            post: seconds(self.slack.post_timeout_seconds),
            answer_check: seconds(self.slack.answer_check_timeout_seconds),
            clock_skew: seconds(self.slack.clock_skew_seconds),
        }
    }

    /// The connect flow's state lifetime and Slack thread-read bound.
    pub(crate) fn connect(&self) -> afd_connector::Timing {
        afd_connector::Timing {
            state_ttl: minutes(self.auth.oauth_state_ttl_minutes),
            slack_read: Duration::from_millis(u64::from(self.slack.thread_read_timeout_ms)),
        }
    }

    /// The identity provider's call timeouts and signing-key/capability lifetimes.
    pub(crate) fn identity(&self) -> crate::identity::Timing {
        crate::identity::Timing {
            provider_timeout: seconds(self.auth.identity_timeout_seconds),
            key_set_timeout: seconds(self.auth.jwks_fetch_timeout_seconds),
            key_set_ttl: minutes(self.auth.jwks_cache_hours).saturating_mul(60),
            key_set_stale_grace: minutes(self.auth.jwks_stale_grace_minutes),
            key_set_refresh_min_interval: seconds(self.auth.jwks_min_refresh_seconds),
            capability_ttl: seconds(self.auth.capability_cache_ttl_seconds),
            capability_stale_grace: minutes(self.auth.capability_stale_grace_minutes),
            capability_cache_count: self.auth.capability_cache_count,
        }
    }

    /// The per-runner metric table's size and the catalogue snapshot's age.
    pub(crate) const fn metric_limits(&self) -> af_observability::producers::Limits {
        af_observability::producers::Limits {
            max_runner_series: self.metrics.max_metric_series,
            model_snapshot_max_age: self.metrics.metric_max_age,
        }
    }

    /// The configured `(max_message_bytes, max_control_message_bytes)` runner bounds.
    pub(crate) fn runner_frame_bounds(&self) -> (usize, usize) {
        (
            usize::try_from(self.runners.max_message_mib)
                .unwrap_or(usize::MAX)
                .saturating_mul(afd_http::body::MIB),
            usize::try_from(self.runners.max_control_message_mib)
                .unwrap_or(usize::MAX)
                .saturating_mul(afd_http::body::MIB),
        )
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
