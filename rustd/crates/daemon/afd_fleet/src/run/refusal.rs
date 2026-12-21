//! Why a run's request to change what its fleet holds was refused.
//!
//! Fieldless, as the task refusal vocabulary is: each is a normal guarded
//! answer the runner turns into `[kind] sentence` for its model, which may
//! correct the call in the same run.

use std::fmt;

use af_core::error_code::{self, ErrorCode};

use crate::error::{Error, ErrorKind};

/// Why an access request, channel delivery, or trigger change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetRefusal {
    /// The workspace vault holds no secret by the name the run asked for.
    AccessNameNotFound,
    /// The workspace has not connected the integration or provider asked for.
    ProviderNotConnected,
    /// The connected integration is handled directly by the daemon (such as
    /// Slack or Pushover) and does not use `request_access`.
    DaemonManagedIntegration,
    /// The Slack app is not a member of the channel named in `message`.
    ChannelNotJoined,
    /// The channel argument passed to `message` is not a valid Slack channel
    /// name or ID.
    ChannelInvalid,
    /// The workspace's Slack grant lacks `channels:read`/`groups:read` and must
    /// be reconnected before channel names can be resolved.
    SlackReconnectRequired,
    /// Slack could not be reached to resolve the named channel before deadline.
    ChannelLookupUnavailable,
    /// The fleet already holds a trigger of that kind for that source.
    TriggerExists,
    /// The workspace vault holds no signing secret by the name a webhook names.
    TriggerSecretNotFound,
}

impl FleetRefusal {
    /// The fixed public code for this refusal.
    #[must_use]
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::AccessNameNotFound => error_code::FLEET_ACCESS_NAME_NOT_FOUND,
            Self::ProviderNotConnected => error_code::FLEET_PROVIDER_NOT_CONNECTED,
            Self::DaemonManagedIntegration => error_code::FLEET_ACCESS_DAEMON_MANAGED,
            Self::ChannelNotJoined => error_code::FLEET_CHANNEL_NOT_JOINED,
            Self::ChannelInvalid => error_code::FLEET_CHANNEL_INVALID,
            Self::SlackReconnectRequired => error_code::FLEET_SLACK_RECONNECT_REQUIRED,
            Self::ChannelLookupUnavailable => error_code::CONNECTOR_VENDOR_DEADLINE,
            Self::TriggerExists => error_code::FLEET_TRIGGER_EXISTS,
            Self::TriggerSecretNotFound => error_code::FLEET_TRIGGER_SECRET_NOT_FOUND,
        }
    }

    /// A sentence the run's model reads, naming no secret value.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::AccessNameNotFound => "the workspace holds no secret by that name",
            Self::ProviderNotConnected => "the workspace has not connected that integration",
            Self::DaemonManagedIntegration => {
                "this integration is handled directly by the daemon; use its dedicated tool such as message or notify"
            }
            Self::ChannelNotJoined => {
                "the Slack app is not in that channel; invite the app to the channel first"
            }
            Self::ChannelInvalid => {
                "channel must be a Slack channel name such as #ops or a Slack channel ID such as C0123456789"
            }
            Self::SlackReconnectRequired => {
                "reconnect Slack in Integrations to enable channel lookup, or pass a Slack channel ID directly"
            }
            Self::ChannelLookupUnavailable => {
                "Slack could not be reached to resolve that channel; try again shortly"
            }
            Self::TriggerExists => "the fleet already has a trigger for that source",
            Self::TriggerSecretNotFound => "the workspace holds no signing secret by that name",
        }
    }
}

impl fmt::Display for FleetRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.detail())
    }
}

impl From<FleetRefusal> for Error {
    fn from(reason: FleetRefusal) -> Self {
        Self::from(ErrorKind::FleetRefused { reason })
    }
}

#[cfg(test)]
mod tests {
    use super::FleetRefusal;

    #[test]
    fn each_refusal_carries_its_own_code_and_a_sentence() {
        let every = [
            FleetRefusal::AccessNameNotFound,
            FleetRefusal::ProviderNotConnected,
            FleetRefusal::DaemonManagedIntegration,
            FleetRefusal::ChannelNotJoined,
            FleetRefusal::ChannelInvalid,
            FleetRefusal::SlackReconnectRequired,
            FleetRefusal::ChannelLookupUnavailable,
            FleetRefusal::TriggerExists,
            FleetRefusal::TriggerSecretNotFound,
        ];
        let codes: std::collections::BTreeSet<_> = every
            .iter()
            .map(|refusal| refusal.code().as_str())
            .collect();

        assert_eq!(codes.len(), every.len(), "{codes:?}");
        for refusal in every {
            assert_eq!(refusal.to_string(), refusal.detail());
            let error = crate::Error::from(refusal);
            assert_eq!(error.code(), refusal.code());
            assert_eq!(error.detail(), refusal.detail());
            assert!(!error.is_datastore_unavailable());
        }
    }
}
