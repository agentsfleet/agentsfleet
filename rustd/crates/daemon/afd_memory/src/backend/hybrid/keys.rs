//! Dynamic OpenAI-compatible API key resolver for [`super::PgHybridBackend`].

use std::fmt;

use af_crypto::secret::SecretString;
use async_trait::async_trait;

/// Dynamic API key resolver for [`super::PgHybridBackend`].
///
/// Reads from the platform administrator workspace vault (`memory-openai`) in
/// production without environment variables or restarts. Returning `None` keeps
/// Postgres `GIN` full-text recall active locally with zero external API keys.
#[async_trait]
pub trait HybridKeySource: Send + Sync + fmt::Debug {
    /// Returns the OpenAI-compatible bearer token if configured, or `None`.
    async fn api_key(&self) -> Option<SecretString>;
}

/// Static key source for unit and integration tests.
pub struct StaticKeySource {
    key: Option<SecretString>,
}

impl StaticKeySource {
    /// Returns a source that always supplies `key`.
    #[must_use]
    pub const fn some(key: SecretString) -> Self {
        Self { key: Some(key) }
    }

    /// Returns a source with no external API key (local Postgres `GIN` mode).
    #[must_use]
    pub const fn none() -> Self {
        Self { key: None }
    }
}

impl fmt::Debug for StaticKeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StaticKeySource")
            .field("configured", &self.key.is_some())
            .finish()
    }
}

#[async_trait]
impl HybridKeySource for StaticKeySource {
    async fn api_key(&self) -> Option<SecretString> {
        self.key
            .as_ref()
            .map(|secret| SecretString::new(secret.expose().to_owned()))
    }
}
