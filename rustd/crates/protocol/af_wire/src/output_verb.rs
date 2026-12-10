//! `PUT /v1/runners/me/runs/{run_id}/output` — a running fleet setting or
//! clearing its proactive output destination.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// Longest output destination address accepted on the wire.
const ADDRESS_MAX_BYTES: usize = 512;

/// Longest output provider slug accepted on the wire.
const PROVIDER_MAX_BYTES: usize = 64;

/// Supported connector slugs for a fleet's proactive output destination.
pub const OUTPUT_PROVIDERS: [&str; 5] = ["slack", "github", "linear", "jira", "zoho"];

/// Whether a fleet posts every proactive turn or stays quiet on `NO_ACTION`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    /// Deliver every proactive turn to the configured output destination.
    #[default]
    Always,
    /// Skip delivery when a proactive turn starts with the `NO_ACTION` marker.
    QuietOk,
}

impl OutputMode {
    /// The stored database spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::QuietOk => "quiet_ok",
        }
    }

    /// Parses a stored or wire spelling.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "always" => Some(Self::Always),
            "quiet_ok" => Some(Self::QuietOk),
            _ => None,
        }
    }
}

/// Request body for `PUT /v1/runners/me/runs/{run_id}/output`.
///
/// Setting `provider` and `address` together configures the fleet's default
/// proactive report destination; omitting both (or sending `null`) clears it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
pub struct SetOutputRequest<'a> {
    /// Run fencing token proving this runner still holds the fleet.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Connected output provider slug (`slack`, `github`, `linear`, `jira`, `zoho`),
    /// or `null` to clear the fleet's output destination.
    #[serde(default, borrow)]
    #[garde(inner(length(bytes, min = 1, max = PROVIDER_MAX_BYTES)))]
    pub provider: Option<Cow<'a, str>>,
    /// Provider-specific destination address (e.g. Slack channel ID `C...`),
    /// or `null` to clear.
    #[serde(default, borrow)]
    #[garde(inner(length(bytes, min = 1, max = ADDRESS_MAX_BYTES)))]
    pub address: Option<Cow<'a, str>>,
    /// Delivery cadence (`always` or `quiet_ok`); defaults to `always` when setting.
    #[serde(default)]
    #[garde(skip)]
    pub mode: Option<OutputMode>,
}

/// Response body for `PUT /v1/runners/me/runs/{run_id}/output`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetOutputResponse<'a> {
    /// Configured output provider slug, or `null` when cleared.
    #[serde(borrow)]
    pub output_provider: Option<Cow<'a, str>>,
    /// Configured output address, or `null` when cleared.
    #[serde(borrow)]
    pub output_address: Option<Cow<'a, str>>,
    /// Configured output mode, or `null` when cleared.
    pub output_mode: Option<OutputMode>,
}

#[cfg(test)]
mod tests {
    use super::{OutputMode, SetOutputRequest, SetOutputResponse};
    use std::borrow::Cow;

    #[test]
    fn output_mode_roundtrips_wire_spellings() {
        assert_eq!(
            OutputMode::parse(OutputMode::Always.as_str()),
            Some(OutputMode::Always)
        );
        assert_eq!(
            OutputMode::parse(OutputMode::QuietOk.as_str()),
            Some(OutputMode::QuietOk)
        );
        assert_eq!(OutputMode::parse("never"), None);
    }

    #[test]
    fn set_output_request_and_response_serialize_cleanly() -> Result<(), serde_json::Error> {
        let req = SetOutputRequest {
            fencing_token: 42,
            provider: Some(Cow::Borrowed("slack")),
            address: Some(Cow::Borrowed("C01234567")),
            mode: Some(OutputMode::QuietOk),
        };
        let json = serde_json::to_string(&req)?;
        let decoded: SetOutputRequest<'_> = serde_json::from_str(&json)?;
        assert_eq!(decoded, req);

        let cleared = SetOutputResponse {
            output_provider: None,
            output_address: None,
            output_mode: None,
        };
        let value = serde_json::to_value(&cleared)?;
        assert_eq!(value.get("output_provider"), Some(&serde_json::Value::Null));
        assert_eq!(value.get("output_address"), Some(&serde_json::Value::Null));
        assert_eq!(value.get("output_mode"), Some(&serde_json::Value::Null));
        Ok(())
    }
}
