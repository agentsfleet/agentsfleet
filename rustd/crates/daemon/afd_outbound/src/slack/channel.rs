//! Resolving a proactive Slack channel target against the workspace's
//! connected Slack bot before posting.

use std::time::Duration;

use af_core::error_code;
use af_core::id::Uuid7;
use afd_connector::Provider;
use afd_connector::slack::{ChannelLookupError, ChannelTarget, resolve_channel};

use super::SlackPoster;

/// Logged when resolving a proactive Slack channel target fails due to an
/// infrastructure or upstream outage.
const EVENT_CHANNEL_LOOKUP_FAILED: &str = "slack_channel_lookup_failed";

/// Logged when a Slack token lacks channel-read scopes and an explicit channel
/// identifier is forwarded unverified to `chat.postMessage`.
const EVENT_CHANNEL_LOOKUP_UNVERIFIED: &str = "slack_channel_lookup_unverified";

/// Why a proactive Slack channel target could not be resolved to a joined ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelResolveFailure {
    /// The workspace has no usable Slack bot grant.
    NotConnected,
    /// The Slack app is not a member of that channel.
    NotInChannel,
    /// The Slack grant lacks `channels:read`/`groups:read` for name lookup.
    ReconnectRequired,
    /// Slack or the credential store could not be reached before the deadline.
    Unavailable,
}

impl SlackPoster {
    /// Resolves a validated proactive Slack channel target against the
    /// workspace's connected Slack bot under `deadline` without holding any
    /// database connection across HTTP.
    pub(crate) async fn resolve_channel_target(
        &self,
        workspace_id: &Uuid7,
        target: &ChannelTarget,
        deadline: Duration,
    ) -> Result<String, ChannelResolveFailure> {
        let identity = match self
            .grants
            .bot_identity(workspace_id, Provider::Slack)
            .await
        {
            Ok(Some(identity)) => identity,
            Ok(None) => return Err(ChannelResolveFailure::NotConnected),
            Err(error) => {
                let error_code = error.code().as_str();
                let reason = error.to_string();
                let event = &EVENT_CHANNEL_LOOKUP_FAILED;
                tracing::warn!(error_code, reason, event);
                return Err(ChannelResolveFailure::Unavailable);
            }
        };
        let lookup_deadline = deadline.min(self.deadlines.answer_check);
        match resolve_channel(
            &self.http,
            &self.api_base,
            &identity.token,
            target,
            lookup_deadline,
        )
        .await
        {
            Ok(channel_id) => Ok(channel_id),
            Err(ChannelLookupError::NotInChannel) => Err(ChannelResolveFailure::NotInChannel),
            Err(ChannelLookupError::MissingScope) => match target {
                ChannelTarget::Id(id) => {
                    let error_code = error_code::FLEET_SLACK_RECONNECT_REQUIRED.as_str();
                    let event = &EVENT_CHANNEL_LOOKUP_UNVERIFIED;
                    tracing::warn!(error_code, event);
                    Ok(id.clone())
                }
                ChannelTarget::Name(_) => Err(ChannelResolveFailure::ReconnectRequired),
            },
            Err(ChannelLookupError::Unavailable(unavailable)) => {
                let error_code = error_code::CONNECTOR_VENDOR_DEADLINE.as_str();
                let reason = unavailable.as_str();
                let event = &EVENT_CHANNEL_LOOKUP_FAILED;
                tracing::warn!(error_code, reason, event);
                Err(ChannelResolveFailure::Unavailable)
            }
        }
    }
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod tests;
