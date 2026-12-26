//! What a stored credential IS, stated by its writer and projected alongside
//! the sealed ciphertext in the same statement.
//!
//! # Confidentiality by construction
//!
//! [`Projection`] holds no field a secret value can fit in: only the stated
//! [`Kind`], optional provider label, sanitized custom-endpoint URL, boolean
//! `has_key`, and for `custom_secret` alone the canonical host and sign-in
//! [`Shape`]. Non-`custom_secret` rows never set `meta_host` or `meta_shape`.

use af_secrets::{Shape, SignIn};
use serde_json::{Map, Value};

/// The `provider` field, required for model-key kinds and forbidden on
/// `custom_secret` and `platform_key`.
pub(crate) const FIELD_PROVIDER: &str = "provider";

/// The `base_url` field, carried only by a custom endpoint.
const FIELD_BASE_URL: &str = "base_url";

/// The `api_key` field, tested for presence and never read out.
const FIELD_API_KEY: &str = "api_key";

/// The provider id that identifies a custom OpenAI-compatible endpoint.
pub const OPENAI_COMPATIBLE_PROVIDER: &str = "openai-compatible";

/// The scheme separator a URL's authority begins after.
const SCHEME_SEPARATOR: &str = "://";

/// What a stored vault row is, stated explicitly by every writer.
///
/// The stored spelling in `vault.secrets.meta_kind` is also the wire spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A workspace sign-in secret (`{token}`, `{username, password}`, or `{headers}` plus optional `host`).
    CustomSecret,
    /// A named model provider's key (`provider != "openai-compatible"`).
    ProviderKey,
    /// An OpenAI-compatible model endpoint (`provider == "openai-compatible"`).
    CustomEndpoint,
    /// A platform-level operational bag stored only in the system workspace.
    PlatformKey,
    /// A customer webhook shared secret (`{ "webhook_secret": "…" }`); never delivered to a run.
    WebhookSecret,
    /// A connected-app credential written only by Connect, refresh, and rotation flows.
    Connection,
    /// A per-workspace checkpoint encryption key written only by the daemon.
    EncryptionKey,
    /// An organization-scoped inline token for a custom remote HTTPS MCP server.
    McpToken,
}

impl Kind {
    /// Every vault row kind known to this daemon.
    pub const ALL: [Self; 8] = [
        Self::CustomSecret,
        Self::ProviderKey,
        Self::CustomEndpoint,
        Self::PlatformKey,
        Self::WebhookSecret,
        Self::Connection,
        Self::EncryptionKey,
        Self::McpToken,
    ];

    /// The stored spelling — the bytes in `meta_kind`, and on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CustomSecret => "custom_secret",
            Self::ProviderKey => "provider_key",
            Self::CustomEndpoint => "custom_endpoint",
            Self::PlatformKey => "platform_key",
            Self::WebhookSecret => "webhook_secret",
            Self::Connection => "connection",
            Self::EncryptionKey => "encryption_key",
            Self::McpToken => "mcp_token",
        }
    }

    /// Parses a stored or wire spelling, returning `None` for any unknown spelling.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == raw)
    }

    /// Whether a tenant/admin secrets HTTP route may create or replace this kind.
    #[must_use]
    pub const fn is_route_writable(self) -> bool {
        matches!(
            self,
            Self::CustomSecret
                | Self::ProviderKey
                | Self::CustomEndpoint
                | Self::PlatformKey
                | Self::WebhookSecret
        )
    }
}

/// The non-secret descriptors written beside a sealed envelope in one statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Projection {
    /// What the credential is, as stated by its writer.
    pub kind: Kind,
    /// The provider label, for `provider_key` and `custom_endpoint`.
    pub provider: Option<Box<str>>,
    /// The custom endpoint URL, when safe to display in plaintext.
    pub base_url: Option<Box<str>>,
    /// Whether a non-empty `api_key` string is present. Never the key.
    pub has_key: bool,
    /// Canonical host for `custom_secret` sign-ins; always `None` for every other kind.
    pub host: Option<Box<str>>,
    /// Sign-in shape for `custom_secret`; always `None` for every other kind.
    pub shape: Option<Shape>,
}

impl Projection {
    /// Builds the projection for a validated `custom_secret` sign-in.
    ///
    /// Only this constructor populates `host` and `shape`, so no other kind
    /// ever carries a sign-in host.
    pub(crate) fn for_custom_secret(sign_in: &SignIn, body: &Map<String, Value>) -> Self {
        Self {
            kind: Kind::CustomSecret,
            provider: None,
            base_url: None,
            has_key: has_non_empty_api_key(body),
            host: sign_in.host().map(Box::from),
            shape: Some(sign_in.shape()),
        }
    }

    /// Builds the projection for every non-`custom_secret` kind.
    ///
    /// `host` and `shape` are unconditionally `None`.
    pub(crate) fn for_non_custom(kind: Kind, body: &Map<String, Value>) -> Self {
        debug_assert_ne!(kind, Kind::CustomSecret);
        let has_key = has_non_empty_api_key(body);
        match kind {
            Kind::ProviderKey => Self {
                kind,
                provider: owned_string(body, FIELD_PROVIDER),
                base_url: None,
                has_key,
                host: None,
                shape: None,
            },
            Kind::CustomEndpoint => Self {
                kind,
                provider: owned_string(body, FIELD_PROVIDER),
                base_url: displayable_base_url(body),
                has_key,
                host: None,
                shape: None,
            },
            Kind::CustomSecret
            | Kind::PlatformKey
            | Kind::WebhookSecret
            | Kind::Connection
            | Kind::EncryptionKey
            | Kind::McpToken => Self {
                kind,
                provider: None,
                base_url: None,
                has_key,
                host: None,
                shape: None,
            },
        }
    }
}

/// Whether the body carries a non-empty `api_key` string.
fn has_non_empty_api_key(body: &Map<String, Value>) -> bool {
    body.get(FIELD_API_KEY)
        .and_then(Value::as_str)
        .is_some_and(|key| !key.is_empty())
}

/// The `base_url` as it may be stored in plaintext, or `None` if it carries userinfo.
fn displayable_base_url(body: &Map<String, Value>) -> Option<Box<str>> {
    let url = body.get(FIELD_BASE_URL).and_then(Value::as_str)?;
    (!raw_authority_has_userinfo(url) && !parsed_userinfo(url)).then(|| url.into())
}

fn raw_authority_has_userinfo(url: &str) -> bool {
    let authority = match url.split_once(SCHEME_SEPARATOR) {
        None => url,
        Some((_scheme, rest)) => rest.split(['/', '?', '#']).next().unwrap_or(rest),
    };
    authority.contains('@')
}

fn parsed_userinfo(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|parsed| !parsed.username().is_empty() || parsed.password().is_some())
}

fn owned_string(body: &Map<String, Value>, field: &str) -> Option<Box<str>> {
    body.get(field).and_then(Value::as_str).map(Box::from)
}

#[cfg(test)]
mod tests;
