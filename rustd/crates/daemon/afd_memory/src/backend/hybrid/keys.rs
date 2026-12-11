//! Dynamic OpenAI-compatible API key resolver for [`super::PgHybridBackend`].

use std::fmt;

use af_crypto::secret::SecretString;
use async_trait::async_trait;

/// Result of resolving the OpenAI-compatible API key for hybrid memory.
pub enum KeyLookup {
    /// A valid API key was loaded from the vault or static test source.
    Configured(SecretString),
    /// No `memory-openai` secret bag (or admin workspace) is configured.
    Unconfigured,
    /// Reading or validating the vault secret failed transiently.
    Failed(String),
}

impl fmt::Debug for KeyLookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configured(_) => f.write_str("KeyLookup::Configured([REDACTED])"),
            Self::Unconfigured => f.write_str("KeyLookup::Unconfigured"),
            Self::Failed(reason) => f.debug_tuple("KeyLookup::Failed").field(reason).finish(),
        }
    }
}

/// Dynamic API key resolver for [`super::PgHybridBackend`].
///
/// Reads from the platform administrator workspace vault (`memory-openai`) in
/// production without environment variables or restarts. Returning
/// [`KeyLookup::Unconfigured`] keeps Postgres `GIN` full-text recall active
/// locally with zero external API keys, while [`KeyLookup::Failed`] lets
/// queued ingest jobs retry instead of dropping turns.
#[async_trait]
pub trait HybridKeySource: Send + Sync + fmt::Debug {
    /// Resolves the OpenAI-compatible bearer token, distinguishing absent
    /// configuration from transient vault/datastore read failures.
    async fn api_key(&self) -> KeyLookup;
}

/// Static key source for unit and integration tests.
pub struct StaticKeySource {
    outcome: StaticOutcome,
}

enum StaticOutcome {
    Configured(SecretString),
    Unconfigured,
    Failed(String),
}

impl StaticKeySource {
    /// Returns a source that always supplies `key`.
    #[must_use]
    pub const fn some(key: SecretString) -> Self {
        Self {
            outcome: StaticOutcome::Configured(key),
        }
    }

    /// Returns a source with no external API key (local Postgres `GIN` mode).
    #[must_use]
    pub const fn none() -> Self {
        Self {
            outcome: StaticOutcome::Unconfigured,
        }
    }

    /// Returns a source that fails with a transient read error.
    #[must_use]
    pub fn failed(reason: impl Into<String>) -> Self {
        Self {
            outcome: StaticOutcome::Failed(reason.into()),
        }
    }
}

impl fmt::Debug for StaticKeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match &self.outcome {
            StaticOutcome::Configured(_) => "configured",
            StaticOutcome::Unconfigured => "unconfigured",
            StaticOutcome::Failed(_) => "failed",
        };
        f.debug_struct("StaticKeySource")
            .field("state", &state)
            .finish()
    }
}

#[async_trait]
impl HybridKeySource for StaticKeySource {
    async fn api_key(&self) -> KeyLookup {
        match &self.outcome {
            StaticOutcome::Configured(secret) => {
                KeyLookup::Configured(SecretString::new(secret.expose().to_owned()))
            }
            StaticOutcome::Unconfigured => KeyLookup::Unconfigured,
            StaticOutcome::Failed(reason) => KeyLookup::Failed(reason.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn static_key_source_distinguishes_configured_unconfigured_and_failed() {
        let configured = StaticKeySource::some(SecretString::new("sk-secret-123".to_owned()));
        assert!(!format!("{configured:?}").contains("sk-secret-123"));
        let lookup = configured.api_key().await;
        assert!(!format!("{lookup:?}").contains("sk-secret-123"));
        assert!(matches!(lookup, KeyLookup::Configured(ref s) if s.expose() == "sk-secret-123"));

        let unconfigured = StaticKeySource::none();
        assert!(format!("{unconfigured:?}").contains("unconfigured"));
        assert!(matches!(
            unconfigured.api_key().await,
            KeyLookup::Unconfigured
        ));

        let failed = StaticKeySource::failed("vault unavailable");
        assert!(format!("{failed:?}").contains("failed"));
        let failed_lookup = failed.api_key().await;
        assert!(format!("{failed_lookup:?}").contains("vault unavailable"));
        assert!(matches!(failed_lookup, KeyLookup::Failed(ref msg) if msg == "vault unavailable"));
    }
}
