//! Problem entries for fleet access and channel-delivery refusals (`UZ-AGT-030..033`).

use super::Problem;
use crate::error_code;

/// This family's entries, in `REGISTRY` order.
pub(super) const FLEET_ACCESS: &[Problem] = &[
    Problem {
        code: error_code::FLEET_ACCESS_DAEMON_MANAGED,
        status: 409,
        title: "Daemon-managed integration",
        hint: "This connected integration is handled directly by the daemon and does not use request_access. Use its dedicated tool (such as message or notify) instead.",
        user_message: None,
    },
    Problem {
        code: error_code::FLEET_CHANNEL_NOT_JOINED,
        status: 409,
        title: "App not in channel",
        hint: "Invite the Slack app to the channel (for example, /invite @agentsfleet in #channel) or pass a channel the app is already a member of, then try again.",
        user_message: None,
    },
    Problem {
        code: error_code::FLEET_CHANNEL_INVALID,
        status: 400,
        title: "Invalid channel target",
        hint: "Pass a Slack channel name such as #ops or a Slack channel ID such as C0123456789.",
        user_message: None,
    },
    Problem {
        code: error_code::FLEET_SLACK_RECONNECT_REQUIRED,
        status: 409,
        title: "Slack reconnect required",
        hint: "Reconnect Slack in Apps & tools to grant channel-read permissions, or pass a Slack channel ID such as C0123456789.",
        user_message: Some(
            "Reconnect Slack in Apps & tools so fleets can resolve channel names automatically.",
        ),
    },
];
