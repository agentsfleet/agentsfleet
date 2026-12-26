//! `/v1/tenants/me/mcp-servers/**` wire shapes.
//!
//! No `skip_serializing_if`: absent optionals serialize as JSON `null` so
//! dashboard and CLI consumers never branch on both `undefined` and `null`.

use std::borrow::Cow;

use af_validate::{TEXT_MAX_CHARS, nul_free};
use serde::{Deserialize, Deserializer, Serialize};

fn default_auth_kind() -> String {
    "none".to_owned()
}

const fn default_enabled() -> bool {
    true
}

/// Three-state nullable patch value distinguishing omitted fields from explicit `null`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum NullablePatch {
    /// Field was omitted from the `PATCH` payload; leave stored value unchanged.
    #[default]
    Absent,
    /// Field was explicitly set to `null`; clear the stored value.
    Clear,
    /// Field was explicitly set to a replacement string.
    Set(String),
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom validator signature takes &Context"
)]
fn bounded_nullable_patch(value: &NullablePatch, &(): &()) -> garde::Result {
    match value {
        NullablePatch::Absent | NullablePatch::Clear => Ok(()),
        NullablePatch::Set(text) => {
            garde::rules::length::chars::apply(text, (1, TEXT_MAX_CHARS))?;
            nul_free(text, &())
        }
    }
}

impl<'de> Deserialize<'de> for NullablePatch {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Option::<String>::deserialize(deserializer)?.map_or(Self::Clear, Self::Set))
    }
}

/// One organization remote HTTP MCP server as returned by read and write endpoints.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpServerView<'a> {
    /// Server identifier (`UUIDv7`).
    pub id: Cow<'a, str>,
    /// Organization-unique lowercase slug (`[a-z0-9-]`).
    pub slug: Cow<'a, str>,
    /// Human-readable server display label.
    pub display_name: Cow<'a, str>,
    /// Remote public `https://` endpoint URL.
    pub endpoint_url: Cow<'a, str>,
    /// Authentication mode: `none`, `bearer_secret`, or `header_secret`.
    pub auth_kind: Cow<'a, str>,
    /// Whether this server holds a sealed organization credential (write-only; value never returned).
    pub has_token: bool,
    /// Custom HTTP auth header name, or `null` unless `auth_kind` is `header_secret`.
    pub auth_header: Option<Cow<'a, str>>,
    /// Whether this server is offered to fleets across the organization.
    pub enabled: bool,
    /// Tool count cached from the most recent successful probe.
    pub cached_tool_count: i32,
    /// Timestamp of the latest probe attempt, or `null` if never probed.
    #[serde(with = "af_wire::instant::option")]
    pub last_probed_at: Option<jiff::Timestamp>,
    /// Sanitized error detail from the most recent failed probe, or `null`.
    pub last_probe_error: Option<Cow<'a, str>>,
    /// Strong resource tag; send it in `If-Match` when updating this server.
    pub etag: String,
    /// Creation timestamp.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
    /// Last update timestamp.
    #[serde(with = "af_wire::instant")]
    pub updated_at: jiff::Timestamp,
}

/// Response body for `GET /v1/tenants/me/mcp-servers`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpServersResponse<'a> {
    /// Configured remote HTTP MCP servers in this organization.
    pub items: Vec<McpServerView<'a>>,
}

/// Request body for `POST /v1/tenants/me/mcp-servers`.
/// Hand-written redacted `Debug` lives in `crate::redact`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateMcpServerRequest {
    /// Organization-unique lowercase slug (`[a-z0-9-]`, 1–64 chars).
    // limit: TL23
    #[garde(length(min = 1, max = 64), custom(nul_free))]
    pub slug: String,
    /// Human-readable server display name (1 to 1,048,576 characters).
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(nul_free))]
    pub display_name: String,
    /// Remote public `https://` endpoint URL (at most 1,048,576 characters).
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(nul_free))]
    pub endpoint_url: String,
    /// Authentication mode (`none`, `bearer_secret`, or `header_secret`).
    #[serde(default = "default_auth_kind")]
    // not a limit: every kind is shorter, and any other word is refused
    #[garde(length(min = 4, max = 32), custom(nul_free))]
    pub auth_kind: String,
    /// Write-only inline bearer token or custom header value (sealed to organization and server).
    #[cfg_attr(
        feature = "openapi",
        schema(write_only = true, extensions(("x-secret-handling" = json!("write-only"))))
    )]
    #[garde(inner(length(chars, max = TEXT_MAX_CHARS), custom(nul_free)))]
    pub token: Option<String>,
    /// Custom HTTP header name (required only for `header_secret`).
    #[garde(inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(nul_free)))]
    pub auth_header: Option<String>,
    /// Whether this server starts enabled (defaults to `true`).
    #[serde(default = "default_enabled")]
    #[garde(skip)]
    pub enabled: bool,
}

/// Request body for `PATCH /v1/tenants/me/mcp-servers/{server_id}`.
/// Hand-written redacted `Debug` lives in `crate::redact`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Default, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
pub struct PatchMcpServerRequest {
    /// Replacement display name (1 to 1,048,576 characters).
    #[garde(inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(nul_free)))]
    pub display_name: Option<String>,
    /// Replacement public `https://` endpoint URL (at most 1,048,576 characters).
    #[garde(inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(nul_free)))]
    pub endpoint_url: Option<String>,
    /// Replacement authentication mode (`none`, `bearer_secret`, `header_secret`).
    // not a limit: every kind is shorter, and any other word is refused
    #[garde(inner(length(min = 4, max = 32), custom(nul_free)))]
    pub auth_kind: Option<String>,
    /// Write-only replacement token (omitted or blank keeps saved token only when routing matches).
    #[cfg_attr(
        feature = "openapi",
        schema(write_only = true, extensions(("x-secret-handling" = json!("write-only"))))
    )]
    #[garde(inner(length(chars, max = TEXT_MAX_CHARS), custom(nul_free)))]
    pub token: Option<String>,
    /// Replacement custom HTTP auth header name, or explicit `null` to clear.
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[serde(default)]
    #[garde(custom(bounded_nullable_patch))]
    pub auth_header: NullablePatch,
    /// Toggle whether fleets receive this server.
    #[garde(skip)]
    pub enabled: Option<bool>,
}

/// One tool discovered by `POST .../mcp-servers/{server_id}/probe`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpProbeToolView<'a> {
    /// Advertised tool identifier.
    pub name: Cow<'a, str>,
    /// Advertised tool description.
    pub description: Cow<'a, str>,
}

/// Response body for `POST /v1/tenants/me/mcp-servers/{server_id}/probe`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpProbeResponse<'a> {
    /// Whether the probe handshake and `tools/list` call succeeded.
    pub ok: bool,
    /// Number of tools advertised by the remote server.
    pub tool_count: usize,
    /// Tools advertised by the remote server.
    pub tools: Vec<McpProbeToolView<'a>>,
    /// End-to-end probe duration in milliseconds.
    pub latency_ms: u64,
    /// Error summary when unsuccessful, or `null` on success.
    pub error: Option<Cow<'a, str>>,
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{
        CreateMcpServerRequest, McpProbeResponse, McpServerView, NullablePatch,
        PatchMcpServerRequest,
    };

    #[test]
    fn nullable_fields_serialize_as_null_not_omitted() -> Result<(), serde_json::Error> {
        let view = McpServerView {
            id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-cd0000000001"),
            slug: Cow::Borrowed("sentry"),
            display_name: Cow::Borrowed("Sentry"),
            endpoint_url: Cow::Borrowed("https://mcp.sentry.dev/mcp"),
            auth_kind: Cow::Borrowed("none"),
            has_token: false,
            auth_header: None,
            enabled: true,
            cached_tool_count: 0,
            last_probed_at: None,
            last_probe_error: None,
            etag: "\"1\"".to_owned(),
            created_at: jiff::Timestamp::constant(1_765_000_000, 0),
            updated_at: jiff::Timestamp::constant(1_765_000_000, 0),
        };
        let value = serde_json::to_value(&view)?;
        assert_eq!(
            value.get("has_token"),
            Some(&serde_json::Value::Bool(false))
        );
        assert_eq!(value.get("secret_name"), None);
        assert_eq!(value.get("auth_header"), Some(&serde_json::Value::Null));
        assert_eq!(value.get("last_probed_at"), Some(&serde_json::Value::Null));
        assert_eq!(
            value.get("last_probe_error"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            value.get("etag").and_then(serde_json::Value::as_str),
            Some("\"1\"")
        );

        let probe = McpProbeResponse {
            ok: true,
            tool_count: 0,
            tools: Vec::new(),
            latency_ms: 42,
            error: None,
        };
        let probe_val = serde_json::to_value(&probe)?;
        assert_eq!(probe_val.get("error"), Some(&serde_json::Value::Null));
        Ok(())
    }

    #[test]
    fn patch_distinguishes_absent_and_explicit_null_and_redacts_tokens()
    -> Result<(), serde_json::Error> {
        let omitted: PatchMcpServerRequest = serde_json::from_str(r#"{"enabled":false}"#)?;
        assert_eq!(omitted.auth_header, NullablePatch::Absent);
        assert_eq!(omitted.token, None);
        assert_eq!(omitted.enabled, Some(false));

        let cleared: PatchMcpServerRequest =
            serde_json::from_str(r#"{"auth_kind":"none","auth_header":null}"#)?;
        assert_eq!(cleared.auth_header, NullablePatch::Clear);

        let created: CreateMcpServerRequest = serde_json::from_str(
            r#"{"slug":"linear","display_name":"Linear","endpoint_url":"https://mcp.linear.app/mcp","auth_kind":"bearer_secret","token":"lin_secret_value_123"}"#,
        )?;
        assert!(!format!("{created:?}").contains("lin_secret_value_123"));

        let patched: PatchMcpServerRequest =
            serde_json::from_str(r#"{"token":"lin_rotated_value_456"}"#)?;
        assert!(!format!("{patched:?}").contains("lin_rotated_value_456"));
        Ok(())
    }
}
