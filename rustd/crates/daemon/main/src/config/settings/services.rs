//! `[nats]`, `[identity]`, `[mcp]` and `[connectors]`.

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
}

impl Default for Nats {
    fn default() -> Self {
        let bounds = afd_bus::wake::QueueBounds::default();
        Self {
            dev_namespace: None,
            wake_queue_capacity_fleets: None,
            default_wake_queue_size: bounds.default,
            max_wake_queue_size: bounds.max,
        }
    }
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Identity {
    #[garde(skip)]
    pub provider: Option<String>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub issuer: Option<String>,
    #[garde(skip)]
    pub audience: Option<String>,
    #[garde(skip)]
    pub client_id: Option<String>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub jwks_url: Option<String>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub api: Option<String>,
    #[garde(skip)]
    pub platform_admin_workspace_id: Option<String>,
}

/// `[mcp]`: the server AI apps connect to. Unset serves none.
#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Mcp {
    /// The server's public address, which its tokens name as their audience.
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub resource_url: Option<String>,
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
}
