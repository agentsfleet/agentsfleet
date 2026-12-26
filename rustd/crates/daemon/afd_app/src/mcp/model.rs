//! Validated domain types for organization remote HTTP MCP servers.

use std::net::IpAddr;

use af_core::net::is_blocked;
use af_crypto::secret::{SecretObject, SecretString};
use afd_vault::{Kind, SecretBody};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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
    /// Attaches `Authorization: Bearer <token>` resolved from the organization credential.
    BearerSecret,
    /// Attaches `<auth_header>: <token>` resolved from the organization credential.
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
    /// Normalizes host case and trailing DNS dot so routing comparisons agree.
    ///
    /// # Errors
    /// Returns `UZ-MCP-003` when the URL is malformed, not HTTPS, or targets a
    /// private or disallowed host.
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_ENDPOINT_URL_LEN {
            return Err(raise::mcp_url_invalid());
        }
        let mut parsed = Url::parse(trimmed).map_err(|_parse| raise::mcp_url_invalid())?;
        if parsed.scheme() != "https"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(raise::mcp_url_invalid());
        }
        let (host, normalized_domain) = match parsed.host() {
            Some(Host::Ipv4(ip)) if is_blocked(IpAddr::V4(ip)) => {
                return Err(raise::mcp_url_invalid());
            }
            Some(Host::Ipv6(ip)) if is_blocked(IpAddr::V6(ip)) => {
                return Err(raise::mcp_url_invalid());
            }
            Some(Host::Domain(domain)) if is_blocked_domain(domain) => {
                return Err(raise::mcp_url_invalid());
            }
            Some(Host::Domain(domain)) => {
                let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
                let changed = normalized != domain;
                (normalized.clone(), changed.then_some(normalized))
            }
            Some(Host::Ipv4(ip)) => (ip.to_string(), None),
            Some(Host::Ipv6(ip)) => (format!("[{ip}]"), None),
            None => return Err(raise::mcp_url_invalid()),
        };
        if let Some(domain) = normalized_domain {
            parsed
                .set_host(Some(&domain))
                .map_err(|_invalid| raise::mcp_url_invalid())?;
        }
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

const BLOCKED_DOMAIN_SUFFIXES: &[&str] = &[
    ".localhost",
    ".local",
    ".internal",
    ".localdomain",
    ".home.arpa",
];

fn is_blocked_domain(domain: &str) -> bool {
    let lower = domain.trim_end_matches('.').to_ascii_lowercase();
    lower.is_empty()
        || !lower.contains('.')
        || lower == "localhost"
        || BLOCKED_DOMAIN_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(suffix))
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

/// Validates a write-only inline MCP token/header value and seals it into a
/// [`SecretBody`] of [`Kind::McpToken`].
///
/// # Errors
/// Returns `UZ-MCP-004` if blank or `UZ-REQ-001` if the value cannot fit in an
/// HTTP header or exceeds vault size bounds.
pub fn validate_inline_token(raw: &str) -> Result<SecretBody> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(raise::mcp_secret_not_found());
    }
    let mut fields = Map::new();
    fields.insert("token".to_owned(), Value::String(trimmed.to_owned()));
    let encoded = serde_json::to_vec(&fields)?;
    let object = SecretObject::parse(&encoded)
        .map_err(|_invalid| raise::mcp_invalid_input("MCP token must be a valid header value"))?;
    SecretBody::from_object(&object, Kind::McpToken)
        .map_err(|_invalid| raise::mcp_invalid_input("MCP token must be a valid HTTP header value"))
}

/// Validates `auth_kind`, inline `token`, and `auth_header` for server creation.
///
/// # Errors
/// Returns `UZ-MCP-004` when a required token is absent, or `UZ-REQ-001` on
/// invalid auth combinations or header names.
pub fn validate_create_auth(
    auth_kind: AuthKind,
    token: Option<&SecretString>,
    auth_header: Option<&str>,
) -> Result<(Option<SecretBody>, Option<String>)> {
    let supplied_token = token
        .map(|secret| secret.expose().trim())
        .filter(|value| !value.is_empty());
    match auth_kind {
        AuthKind::None => {
            if supplied_token.is_some()
                || auth_header.is_some_and(|header| !header.trim().is_empty())
            {
                return Err(raise::mcp_invalid_input(
                    "auth_kind=none accepts neither token nor auth_header",
                ));
            }
            Ok((None, None))
        }
        AuthKind::BearerSecret => {
            let raw = supplied_token.ok_or_else(raise::mcp_secret_not_found)?;
            if auth_header.is_some_and(|header| !header.trim().is_empty()) {
                return Err(raise::mcp_invalid_input(
                    "auth_kind=bearer_secret does not accept auth_header",
                ));
            }
            Ok((Some(validate_inline_token(raw)?), None))
        }
        AuthKind::HeaderSecret => {
            let raw = supplied_token.ok_or_else(raise::mcp_secret_not_found)?;
            let header = auth_header
                .map(validate_auth_header)
                .transpose()?
                .ok_or_else(|| {
                    raise::mcp_invalid_input("auth_kind=header_secret requires auth_header")
                })?;
            Ok((Some(validate_inline_token(raw)?), Some(header)))
        }
    }
}

/// Extracts the bearer/header token from a sealed organization credential JSON object.
///
/// Accepts a valid `mcp_token` `{token}` object or a hosted MCP OAuth
/// `connection` carrying `access_token`. Never guesses arbitrary field names.
#[must_use]
pub fn extract_secret_token(plaintext: &[u8]) -> Option<SecretString> {
    let value: Value = serde_json::from_slice(plaintext).ok()?;
    let object = value.as_object()?;
    if let Ok(sign_in) = af_secrets::SignIn::parse(object) {
        return sign_in
            .token()
            .map(|token| SecretString::new(token.to_owned()));
    }
    if object.contains_key("provider") {
        return None;
    }
    object
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(|token| SecretString::new(token.to_owned()))
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
