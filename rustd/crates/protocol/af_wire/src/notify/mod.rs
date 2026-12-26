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

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use garde::Validate as _;

    use super::{NotifyPriority, NotifyRequest, NotifyResponse};

    #[test]
    fn notify_request_round_trips_and_defaults_priority_to_normal()
    -> Result<(), Box<dyn std::error::Error>> {
        let json = r#"{"fencing_token":4,"item_id":"01900000-0000-7000-8000-000000000001","call_number":2,"message":"Deploy finished"}"#;
        let parsed: NotifyRequest<'_> = serde_json::from_str(json)?;
        assert_eq!(parsed.priority, NotifyPriority::Normal);
        assert_eq!(parsed.title, None);
        parsed.validate()?;

        let with_title = NotifyRequest {
            fencing_token: 4,
            item_id: Cow::Borrowed("01900000-0000-7000-8000-000000000001"),
            call_number: 2,
            message: Cow::Borrowed("Deploy finished"),
            title: Some(Cow::Borrowed("Release")),
            priority: NotifyPriority::High,
        };
        let encoded = serde_json::to_string(&with_title)?;
        let decoded: NotifyRequest<'_> = serde_json::from_str(&encoded)?;
        assert_eq!(decoded, with_title);
        assert_eq!(
            serde_json::to_string(&NotifyResponse { delivered: true })?,
            r#"{"delivered":true}"#
        );
        assert_eq!(NotifyPriority::Low.as_str(), "low");
        assert_eq!(NotifyPriority::Normal.as_str(), "normal");
        assert_eq!(NotifyPriority::High.as_str(), "high");
        Ok(())
    }

    #[test]
    fn notify_request_rejects_empty_message_nul_and_unknown_fields() {
        let empty = NotifyRequest {
            fencing_token: 1,
            item_id: Cow::Borrowed("01900000-0000-7000-8000-000000000001"),
            call_number: 1,
            message: Cow::Borrowed(""),
            title: None,
            priority: NotifyPriority::Low,
        };
        assert!(empty.validate().is_err(), "empty message must fail");

        let with_nul = NotifyRequest {
            message: Cow::Borrowed("ok"),
            title: Some(Cow::Borrowed("bad\0title")),
            ..empty
        };
        assert!(with_nul.validate().is_err(), "NUL in title must fail");

        let extra = r#"{"fencing_token":1,"item_id":"01900000-0000-7000-8000-000000000001","call_number":1,"message":"hi","token":"leak"}"#;
        assert!(
            serde_json::from_str::<NotifyRequest<'_>>(extra).is_err(),
            "unknown field token must be refused"
        );
    }
}
