//! The runner's notifications verb: a fleet sending a push notification
//! through the daemon without ever holding Pushover credentials.
//!
//! Each request names its call's `item_id` and `call_number`, so the daemon
//! claims it under `run::effect` (`Landing::OncePerTurn`) and replays the
//! recorded answer on retries rather than notifying twice.

use std::borrow::Cow;
use std::time::Duration;

use af_validate::nul_free;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// The longest the daemon spends delivering one notification before answering
/// `NOTIFY_DEADLINE_EXCEEDED`.
///
/// Declared beside the request because both ends depend on it: the runner's
/// call timeout (`CALL_TIMEOUT_MIN_SECONDS`) must outlast it (pinned at compile
/// time in `afr_supervisor::config::tuning`).
// limit: CN08
pub const NOTIFY_DEADLINE: Duration = Duration::from_secs(12);

/// Urgency level of a push notification.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyPriority {
    /// Quiet delivery without sound.
    Low,
    /// The recipient's default delivery settings.
    #[default]
    Normal,
    /// High-priority delivery that may bypass quiet hours.
    High,
}

impl NotifyPriority {
    /// Stable lowercase spelling for logs and wire labels.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }
}

/// `POST /v1/runners/me/runs/{run_id}/notifications` request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NotifyRequest<'a> {
    /// The run's fencing token; a holder the fleet has superseded is refused.
    #[garde(skip)]
    pub fencing_token: u64,
    /// The item this call is: a `UUIDv7` the runner mints once per call.
    /// A retry sends it again and gets the first notification's answer.
    #[serde(borrow)]
    #[garde(skip)]
    pub item_id: Cow<'a, str>,
    /// The call's number within its run, from 1, as its record names it.
    #[garde(skip)]
    pub call_number: u64,
    /// Body of the notification: nonempty, with no NUL character.
    #[serde(borrow)]
    #[cfg_attr(feature = "openapi", schema(min_length = 1))]
    #[garde(length(bytes, min = 1), custom(nul_free))]
    pub message: Cow<'a, str>,
    /// Optional heading shown above the message.
    #[serde(default, borrow, skip_serializing_if = "Option::is_none")]
    #[garde(inner(custom(nul_free)))]
    pub title: Option<Cow<'a, str>>,
    /// Urgency level; defaults to `normal`.
    #[serde(default)]
    #[garde(skip)]
    pub priority: NotifyPriority,
}

/// What delivering a notification did.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyResponse {
    /// `true` once the notification vendor accepted the delivery.
    pub delivered: bool,
}
