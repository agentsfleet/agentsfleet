//! Reads the platform-owned `memory-openai` secret bag from the administrator
//! workspace vault (`M269_001`). No environment variables or restarts required.

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_memory::backend::hybrid::{HybridKeySource, VAULT_BAG_NAME};
use afd_vault::Vault;
use afd_vault::bag::{self, Bag, BagFault};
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
        bag::secret(stored.api_key, "api_key").map(Self)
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
    async fn api_key(&self) -> Option<SecretString> {
        match self
            .vault
            .bag::<MemoryOpenAiKey>(self.admin_workspace.as_ref(), VAULT_BAG_NAME)
            .await
        {
            Ok(read) => bag::usable(
                read,
                VAULT_BAG_NAME,
                EVENT_KEY_UNUSABLE,
                af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
            )
            .map(|key| key.0),
            Err(err) => {
                let reason = err.to_string();
                tracing::warn!(
                    reason,
                    event = EVENT_KEY_UNUSABLE,
                    "failed to read memory-openai secret bag from admin workspace vault"
                );
                None
            }
        }
    }
}
