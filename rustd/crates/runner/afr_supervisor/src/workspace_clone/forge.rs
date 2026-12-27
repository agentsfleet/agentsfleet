//! Extensible git-forge registry for host-side repository mirroring.
//!
//! Adding a new git provider (GitLab, Bitbucket, `code.storage`, self-hosted) is
//! one [`GitForge`] implementation registered in [`Forges::SHIPPED`] — no edits
//! to mirroring, checkout, or HTTP auth framing.

use std::fmt;

use base64::Engine as _;
use zeroize::Zeroizing;

use crate::error::{self, Result};

/// One git hosting forge the runner knows how to mirror and fetch over HTTPS.
pub trait GitForge: Send + Sync {
    /// Stored provider slug (`"github"`, `"gitlab"`, ...).
    fn provider(&self) -> &'static str;
    /// Base origin URL ending in `/` (e.g. `"https://github.com/"`).
    fn origin(&self) -> &'static str;
    /// Basic-auth username paired with the minted credential token.
    fn token_user(&self) -> &'static str;

    /// Builds the remote fetch URL for `repository` under `origin`.
    /// Override for forges whose clone URL layout differs from `{origin}{repository}.git`.
    fn remote_url(&self, origin: &str, repository: &str) -> String {
        format!("{origin}{repository}.git")
    }

    /// Builds the `Authorization` header presented on git HTTP fetches.
    /// Override for forges that accept Bearer or custom auth schemes instead of Basic.
    fn authorization_header(&self, token: &str) -> Zeroizing<String> {
        basic_authorization(self.token_user(), token)
    }
}

/// Formats an HTTP `Authorization: Basic` header from `token_user:token`,
/// zeroizing intermediate buffers on drop.
#[must_use]
pub(super) fn basic_authorization(token_user: &str, token: &str) -> Zeroizing<String> {
    let credentials = Zeroizing::new(format!("{token_user}:{token}"));
    let encoded =
        Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(credentials.as_bytes()));
    Zeroizing::new(format!("Authorization: Basic {}", encoded.as_str()))
}

/// GitHub (`github.com`) forge using installation-token basic auth.
#[derive(Debug, Clone, Copy, Default)]
pub struct GitHub;

impl GitForge for GitHub {
    fn provider(&self) -> &'static str {
        "github"
    }

    fn origin(&self) -> &'static str {
        "https://github.com/"
    }

    fn token_user(&self) -> &'static str {
        "x-access-token"
    }
}

/// GitLab (`gitlab.com`) forge using OAuth token basic auth.
#[derive(Debug, Clone, Copy, Default)]
pub struct GitLab;

impl GitForge for GitLab {
    fn provider(&self) -> &'static str {
        "gitlab"
    }

    fn origin(&self) -> &'static str {
        "https://gitlab.com/"
    }

    fn token_user(&self) -> &'static str {
        "oauth2"
    }
}

/// Registry of supported [`GitForge`] implementations.
#[derive(Clone, Copy)]
pub struct Forges {
    entries: &'static [&'static dyn GitForge],
}

impl Forges {
    /// Shipped git providers (`github`, `gitlab`).
    pub const SHIPPED: Self = Self {
        entries: &[&GitHub, &GitLab],
    };

    /// Creates a registry from a caller-provided slice of forge implementations.
    #[must_use]
    pub const fn new(entries: &'static [&'static dyn GitForge]) -> Self {
        Self { entries }
    }

    /// Resolves `provider` (case-insensitive) to its [`GitForge`].
    #[must_use]
    pub fn resolve(&self, provider: &str) -> Option<&'static dyn GitForge> {
        self.entries
            .iter()
            .copied()
            .find(|forge| forge.provider().eq_ignore_ascii_case(provider))
    }
}

impl fmt::Debug for Forges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let providers: Vec<&'static str> = self.entries.iter().map(|f| f.provider()).collect();
        f.debug_struct("Forges")
            .field("providers", &providers)
            .finish()
    }
}

/// Resolves the effective clone origin URL: test override, validated dynamic
/// connector origin (`https://`, public host, no credentials/query/fragment),
/// or the [`GitForge`]'s default public origin.
pub(super) fn resolve_origin(
    origin_override: Option<&str>,
    checkout_origin: Option<&str>,
    forge: &dyn GitForge,
) -> Result<String> {
    if let Some(overridden) = origin_override {
        return Ok(overridden.to_owned());
    }
    checkout_origin.map_or_else(|| Ok(forge.origin().to_owned()), parse_dynamic_origin)
}

fn parse_dynamic_origin(dynamic: &str) -> Result<String> {
    let trimmed = dynamic.trim();
    if dynamic.chars().any(char::is_control)
        || trimmed.chars().any(|ch| ch.is_whitespace() || ch == '\\')
        || !trimmed.starts_with("https://")
        || trimmed.starts_with("https:///")
    {
        return Err(error::config(
            "app-supplied git origin must be a valid https:// URL",
        ));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|_parse| error::config("app-supplied git origin must be a valid https URL"))?;
    let is_localhost = parsed.host_str().is_some_and(|raw| {
        let host = raw.trim_end_matches('.');
        host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".localhost")
    });
    if parsed.scheme() != "https"
        || parsed.host().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || is_localhost
        || af_egress::blocked_literal(&parsed)
    {
        return Err(error::config(
            "app-supplied git origin must be a public https URL without credentials or query",
        ));
    }
    let mut normalized = parsed.to_string();
    if !normalized.ends_with('/') {
        normalized.push('/');
    }
    Ok(normalized)
}

#[cfg(test)]
#[path = "forge_tests.rs"]
mod tests;
