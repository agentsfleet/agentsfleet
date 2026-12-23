//! Fleet access and channel-delivery refusal codes (`UZ-AGT-*`).

use super::ErrorCode;

/// A run called `request_access` on a connected integration that the daemon
/// handles directly (such as Slack or Pushover) rather than minting a token.
///
/// A 409: the integration is connected, and the fleet should use its dedicated
/// tool (such as `message` or `notify`) instead of `request_access`.
pub const FLEET_ACCESS_DAEMON_MANAGED: ErrorCode = ErrorCode::declare("UZ-AGT-030");

/// A run tried to post proactively to a Slack channel the Slack app is not a
/// member of.
///
/// A 409: `chat:write` only posts where a person invited the app, so inviting
/// the app to the channel resolves the refusal on retry.
pub const FLEET_CHANNEL_NOT_JOINED: ErrorCode = ErrorCode::declare("UZ-AGT-031");

/// A run passed a malformed Slack channel target to `message`.
///
/// A 400: a channel target must be a Slack channel name (`#ops` or `ops`) or a
/// Slack channel ID (`C…`, `G…`, `D…`).
pub const FLEET_CHANNEL_INVALID: ErrorCode = ErrorCode::declare("UZ-AGT-032");

/// A workspace's Slack connection predates `channels:read,groups:read` and must
/// be reconnected before channel names can be resolved.
///
/// A 409: reconnecting Slack in Integrations grants channel lookup, or the
/// caller may pass a canonical channel ID directly.
pub const FLEET_SLACK_RECONNECT_REQUIRED: ErrorCode = ErrorCode::declare("UZ-AGT-033");

/// No configured checkout repository matches that identifier on this fleet (404).
pub const FLEET_REPOSITORY_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-AGT-034");
