//! Fleet access and channel-delivery refusal codes (`UZ-AGT-*`).
//!
//! `UZ-AGT-030` stays unassigned; daemon-managed apps now use the same
//! per-fleet restriction and restore path as other connected apps.

use super::ErrorCode;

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

/// An organization's Slack connection predates `channels:read,groups:read` and must
/// be reconnected before channel names can be resolved.
///
/// A 409: reconnecting Slack in Apps & tools grants channel lookup, or the
/// caller may pass a canonical channel ID directly.
pub const FLEET_SLACK_RECONNECT_REQUIRED: ErrorCode = ErrorCode::declare("UZ-AGT-033");
