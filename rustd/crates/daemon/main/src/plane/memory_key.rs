//! Reads the platform-owned `memory-openai` secret bag from the administrator
//! workspace vault. No environment variables or restarts required.

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_memory::backend::hybrid::{HybridKeySource, KeyLookup};
use afd_vault::Vault;
use afd_vault::bag::{self, Bag, BagFault};
use afd_vault::platform::MEMORY_OPENAI;
use async_trait::async_trait;

const EVENT_KEY_UNUSABLE: &str = "memory_openai_key_unusable";

struct MemoryOpenAiKey(SecretString);

#[derive(serde::Deserialize)]
struct Stored {
    api_key: Option<SecretString>,
}

impl Bag for MemoryOpenAiKey {
    type Stored = Stored;

    fn from_stored(stored: Stored) -> Result<Self, BagFault> {
        let key = bag::secret(stored.api_key, "api_key")?;
        if key.expose().trim().is_empty() {
            return Err(BagFault::Missing("api_key"));
        }
        Ok(Self(key))
    }
}

/// Resolves the `memory-openai` secret bag from the platform administrator workspace vault.
#[derive(Debug, Clone)]
pub(super) struct VaultMemoryKeySource {
    vault: Vault,
    admin_workspace: Option<Uuid7>,
}

impl VaultMemoryKeySource {
    /// Builds a vault-backed key source scoped to `admin_workspace`.
    #[must_use]
    pub(super) const fn new(vault: Vault, admin_workspace: Option<Uuid7>) -> Self {
        Self {
            vault,
            admin_workspace,
        }
    }
}

#[async_trait]
impl HybridKeySource for VaultMemoryKeySource {
    async fn api_key(&self) -> KeyLookup {
        match self
            .vault
            .bag::<MemoryOpenAiKey>(self.admin_workspace.as_ref(), MEMORY_OPENAI)
            .await
        {
            Ok(Ok(key)) => KeyLookup::Configured(key.0),
            Ok(Err(BagFault::Absent)) => KeyLookup::Unconfigured,
            Ok(Err(fault)) => {
                fault.warn(
                    EVENT_KEY_UNUSABLE,
                    MEMORY_OPENAI,
                    af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
                );
                KeyLookup::Failed(format!("invalid {MEMORY_OPENAI} bag: {fault}"))
            }
            Err(err) => {
                let Logged { error_code, reason } = err.logged();
                tracing::warn!(
                    error_code,
                    reason,
                    event = EVENT_KEY_UNUSABLE,
                    "failed to read memory-openai secret bag from admin workspace vault"
                );
                KeyLookup::Failed(reason)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bag_schema_accepts_non_empty_api_key_and_rejects_missing_or_blank() {
        let ok = MemoryOpenAiKey::from_stored(Stored {
            api_key: Some(SecretString::new("sk-live-123".to_owned())),
        });
        assert!(ok.is_ok_and(|key| key.0.expose() == "sk-live-123"));

        let missing = MemoryOpenAiKey::from_stored(Stored { api_key: None });
        assert!(matches!(missing, Err(BagFault::Missing("api_key"))));

        let blank = MemoryOpenAiKey::from_stored(Stored {
            api_key: Some(SecretString::new("   ".to_owned())),
        });
        assert!(matches!(blank, Err(BagFault::Missing("api_key"))));
    }
}
