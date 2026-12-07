//! `[nats]`, `[identity]` and `[connectors]`.

use garde::Validate;
use serde::Deserialize;

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Nats {
    #[garde(skip)]
    pub dev_namespace: Option<String>,
    #[garde(range(min = 1, max = self.max_wake_queue_size))]
    pub wake_queue_capacity_fleets: Option<usize>,
    /// Wake-ups held per daemon when nothing else sets the queue's size.
    #[garde(range(min = 1, max = self.max_wake_queue_size))]
    pub default_wake_queue_size: usize,
    /// The most the wake queue may be raised to.
    #[garde(range(min = 1))]
    pub max_wake_queue_size: usize,
    /// Local broadcast channel depth per NATS subscription.
    #[garde(skip)]
    pub channel_capacity: usize,
    /// Client buffer depth per native NATS subscription.
    #[garde(skip)]
    pub subscription_capacity: usize,
    /// NATS seed connection timeout at boot, in milliseconds.
    #[garde(skip)]
    pub connect_timeout_ms: u64,
    /// NATS publish and flush deadline, in milliseconds.
    #[garde(skip)]
    pub publish_deadline_ms: u64,
    /// Pre-disconnect window owed a reconnect gap marker, in milliseconds.
    #[garde(skip)]
    pub debt_window_ms: u64,
    /// Maximum subjects tracked in disconnect debt before global gap fallback.
    #[garde(skip)]
    pub debt_subjects_max: usize,
}

impl Default for Nats {
    fn default() -> Self {
        let bounds = afd_bus::wake::QueueBounds::default();
        let tuning = afd_bus::nats::Tuning::default();
        Self {
            dev_namespace: None,
            wake_queue_capacity_fleets: None,
            default_wake_queue_size: bounds.default,
            max_wake_queue_size: bounds.max,
            channel_capacity: tuning.channel_capacity,
            subscription_capacity: tuning.subscription_capacity,
            connect_timeout_ms: tuning.connect_timeout_ms,
            publish_deadline_ms: tuning.publish_deadline_ms,
            debt_window_ms: tuning.debt_window_ms,
            debt_subjects_max: tuning.debt_subjects_max,
        }
    }
}

impl Nats {
    /// Collects the six NATS adapter limits for `afd_bus::nats::Tuning::prove`.
    pub(in crate::config) const fn tuning(&self) -> afd_bus::nats::Tuning {
        afd_bus::nats::Tuning {
            channel_capacity: self.channel_capacity,
            subscription_capacity: self.subscription_capacity,
            connect_timeout_ms: self.connect_timeout_ms,
            publish_deadline_ms: self.publish_deadline_ms,
            debt_window_ms: self.debt_window_ms,
            debt_subjects_max: self.debt_subjects_max,
        }
    }
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Identity {
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub issuer: Option<String>,
    #[garde(skip)]
    pub audience: Option<String>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub jwks_url: Option<String>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub clerk_api_base: Option<String>,
    #[garde(skip)]
    pub platform_admin_workspace_id: Option<String>,
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Connectors {
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub slack_api_url: Option<String>,
    #[garde(dive)]
    pub github: crate::config::tuning::GithubTuning,
    #[garde(dive)]
    pub slack: crate::config::tuning::SlackTuning,
    #[garde(dive)]
    pub mail: crate::config::tuning::MailTuning,
    #[garde(dive)]
    pub qstash: crate::config::tuning::QstashTuning,
    #[garde(dive)]
    pub webhooks: crate::config::tuning::WebhooksTuning,
}
