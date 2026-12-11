//! Validated domain types for workspace remote HTTP MCP servers.

use std::net::IpAddr;

use af_core::net::is_blocked;
use af_crypto::secret::SecretString;
use afd_vault::SecretName;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

pub use super::record::{
    EnabledMcpServer, McpServerPatch, McpServerRecord, NewMcpServer, ProbeOutcome, ProbedTool,
};
use crate::error::{Result, raise};

/// Maximum length of an MCP server slug.
pub const MAX_SLUG_LEN: usize = 32;
/// Maximum length of a display name.
pub const MAX_DISPLAY_NAME_LEN: usize = 128;
/// Maximum length of an endpoint URL.
pub const MAX_ENDPOINT_URL_LEN: usize = 2_048;
/// Maximum length of a custom auth header name.
pub const MAX_AUTH_HEADER_LEN: usize = 128;
/// Maximum length of a persisted probe error summary.
pub const MAX_PROBE_ERROR_LEN: usize = 512;

/// How `agentsfleet` authenticates to a remote HTTP MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    /// No authentication header is attached.
    None,
    /// Attaches `Authorization: Bearer <secret>` resolved from the workspace vault.
    BearerSecret,
    /// Attaches `<auth_header>: <secret>` resolved from the workspace vault.
    HeaderSecret,
}

impl AuthKind {
    /// Wire and storage spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::BearerSecret => "bearer_secret",
            Self::HeaderSecret => "header_secret",
        }
    }

    /// Parses a stored or wire spelling.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "none" => Some(Self::None),
            "bearer_secret" => Some(Self::BearerSecret),
            "header_secret" => Some(Self::HeaderSecret),
            _ => None,
        }
    }
}

/// Validated lowercase slug (`[a-z0-9-]`, 1–32 chars, no leading/trailing `-`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct McpSlug(String);

impl McpSlug {
    /// Parses and validates a slug.
    ///
    /// # Errors
    /// Returns [`Error`] with `UZ-REQ-001` when empty, over 32 characters, or
    /// carrying characters outside `[a-z0-9-]`.
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        let valid = !trimmed.is_empty()
            && trimmed.len() <= MAX_SLUG_LEN
            && !trimmed.starts_with('-')
            && !trimmed.ends_with('-')
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !valid {
            return Err(raise::mcp_invalid_input(
                "MCP slug must be 1-32 lowercase letters, digits, or hyphens",
            ));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Borrowed slug text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated remote HTTPS MCP endpoint URL targeting a public host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpEndpointUrl {
    raw: String,
    host: String,
}

impl McpEndpointUrl {
    /// Parses and validates a public HTTPS MCP server URL.
    ///
    /// Rejects non-HTTPS schemes, embedded userinfo, loopback/private/metadata
    /// IP literals, and `localhost` / `.localhost` / `.internal` / `.local` hosts.
    ///
    /// # Errors
    /// Returns `UZ-MCP-003` when the URL is malformed, not HTTPS, or targets a
    /// private or disallowed host.
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_ENDPOINT_URL_LEN {
            return Err(raise::mcp_url_invalid());
        }
        let parsed = Url::parse(trimmed).map_err(|_parse| raise::mcp_url_invalid())?;
        if parsed.scheme() != "https"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(raise::mcp_url_invalid());
        }
        let host = match parsed.host() {
            Some(Host::Ipv4(ip)) if is_blocked(IpAddr::V4(ip)) => {
                return Err(raise::mcp_url_invalid());
            }
            Some(Host::Ipv6(ip)) if is_blocked(IpAddr::V6(ip)) => {
                return Err(raise::mcp_url_invalid());
            }
            Some(Host::Domain(domain)) if is_blocked_domain(domain) => {
                return Err(raise::mcp_url_invalid());
            }
            Some(Host::Domain(domain)) => domain.trim_end_matches('.').to_ascii_lowercase(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => format!("[{ip}]"),
            None => return Err(raise::mcp_url_invalid()),
        };
        Ok(Self {
            raw: parsed.to_string(),
            host,
        })
    }

    /// Normalized URL string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Canonical lowercase host (without port).
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }
}

fn is_blocked_domain(domain: &str) -> bool {
    let lower = domain.trim_end_matches('.').to_ascii_lowercase();
    lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || std::path::Path::new(&lower)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("local"))
        || lower.ends_with(".internal")
        || lower.parse::<IpAddr>().is_ok_and(is_blocked)
}

/// Validates a custom auth header name for `AuthKind::HeaderSecret`.
///
/// # Errors
/// Returns `UZ-REQ-001` if empty, over 128 chars, invalid HTTP token, or `host`.
pub fn validate_auth_header(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_AUTH_HEADER_LEN
        || trimmed.eq_ignore_ascii_case("host")
        || reqwest::header::HeaderName::from_bytes(trimmed.as_bytes()).is_err()
    {
        return Err(raise::mcp_invalid_input(
            "MCP auth header must be a valid HTTP header name",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates display name length and non-emptiness.
///
/// # Errors
/// Returns `UZ-REQ-001` if blank or over 128 chars.
pub fn validate_display_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DISPLAY_NAME_LEN {
        return Err(raise::mcp_invalid_input(
            "MCP display name must be 1-128 characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates `auth_kind`, `secret_name`, and `auth_header` together.
///
/// # Errors
/// Returns `UZ-REQ-001` on invalid combinations.
pub fn validate_auth_parts(
    auth_kind: AuthKind,
    secret_name: Option<&str>,
    auth_header: Option<&str>,
) -> Result<(Option<SecretName>, Option<String>)> {
    match auth_kind {
        AuthKind::None => {
            if secret_name.is_some_and(|s| !s.trim().is_empty())
                || auth_header.is_some_and(|s| !s.trim().is_empty())
            {
                return Err(raise::mcp_invalid_input(
                    "auth_kind=none accepts neither secret_name nor auth_header",
                ));
            }
            Ok((None, None))
        }
        AuthKind::BearerSecret => {
            let name = parse_required_secret(secret_name)?;
            if auth_header.is_some_and(|s| !s.trim().is_empty()) {
                return Err(raise::mcp_invalid_input(
                    "auth_kind=bearer_secret does not accept auth_header",
                ));
            }
            Ok((Some(name), None))
        }
        AuthKind::HeaderSecret => {
            let name = parse_required_secret(secret_name)?;
            let header = auth_header
                .map(validate_auth_header)
                .transpose()?
                .ok_or_else(|| {
                    raise::mcp_invalid_input("auth_kind=header_secret requires auth_header")
                })?;
            Ok((Some(name), Some(header)))
        }
    }
}

fn parse_required_secret(secret_name: Option<&str>) -> Result<SecretName> {
    let raw = secret_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| raise::mcp_invalid_input("auth_kind requires secret_name"))?;
    SecretName::parse(raw)
        .map_err(|_invalid| raise::mcp_invalid_input("secret_name is not a valid vault name"))
}

/// Extracts the bearer/header credential string from a sealed workspace vault JSON object.
#[must_use]
pub fn extract_secret_token(plaintext: &[u8]) -> Option<SecretString> {
    let value: serde_json::Value = serde_json::from_slice(plaintext).ok()?;
    let object = value.as_object()?;
    if object
        .get("provider")
        .is_some_and(serde_json::Value::is_string)
    {
        return None;
    }
    for preferred in ["token", "access_token", "api_key", "key", "value", "bearer"] {
        if let Some(found) = object.get(preferred).and_then(serde_json::Value::as_str)
            && !found.is_empty()
        {
            return Some(SecretString::new(found.to_owned()));
        }
    }
    let mut non_host = object
        .iter()
        .filter(|(k, _)| {
            !k.eq_ignore_ascii_case("host") && !k.eq_ignore_ascii_case("refresh_token")
        })
        .filter_map(|(_, v)| v.as_str().filter(|s| !s.is_empty()));
    let only = non_host.next()?;
    if non_host.next().is_some() {
        return None;
    }
    Some(SecretString::new(only.to_owned()))
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
