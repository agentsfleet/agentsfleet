//! Extensible git-forge registry for host-side repository mirroring.
//!
//! Adding a new git provider (GitLab, Bitbucket, `code.storage`, self-hosted) is
//! one [`GitForge`] implementation registered in [`Forges::SHIPPED`] — no edits
//! to mirroring, checkout, or HTTP auth framing.

use std::fmt;

use base64::Engine as _;
use zeroize::Zeroizing;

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

#[cfg(test)]
#[path = "forge_tests.rs"]
mod tests;
