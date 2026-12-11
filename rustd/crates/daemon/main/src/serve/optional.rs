//! Optional boot surfaces that degrade without refusing the daemon.

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use af_observability::Analytics;
use afd_vault::Vault;
use afd_vault::bag::{self, Bag, BagFault};

use crate::identity::Capabilities;

/// Admin workspace vault bag holding the `PostHog` project API key (`{"api_key":"..."}`).
pub const POSTHOG_VAULT_BAG_NAME: &str = "posthog-analytics";

/// Warn event logged when `posthog-analytics` exists in the vault but is unreadable or malformed.
const EVENT_POSTHOG_BAG_UNUSABLE: &str = "posthog_analytics_bag_unusable";

struct PostHogAnalyticsKey(SecretString);

#[derive(serde::Deserialize)]
struct StoredPostHogBag {
    api_key: Option<SecretString>,
}

impl Bag for PostHogAnalyticsKey {
    type Stored = StoredPostHogBag;

    fn from_stored(stored: StoredPostHogBag) -> Result<Self, BagFault> {
        let key = bag::secret(stored.api_key, "api_key")?;
        if key.expose().trim().is_empty() {
            return Err(BagFault::Missing("api_key"));
        }
        Ok(Self(key))
    }
}

/// Says which identity surfaces this instance can actually serve.
pub(super) fn announce_identity(capabilities: &Capabilities) {
    match capabilities {
        Capabilities::Provider(_built) => {
            {
                let (event, message) = (
                    &"identity_provider_configured",
                    format_args!(
                        "identity provider configured — tenant and runner planes both serve"
                    ),
                );
                tracing::info!(message, event);
            };
        }
        Capabilities::Unconfigured(_absent) => {
            let code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
            {
                let (error_code, event, message) = (
                    &code,
                    &"identity_provider_unusable",
                    format_args!(
                        "identity provider unusable — the runner plane serves normally \
                 and every tenant-plane capability read answers unavailable"
                    ),
                );
                tracing::warn!(message, error_code, event);
            };
        }
    }
}

/// Loads `PostHog` product analytics ONCE post-database from the admin workspace's
/// `posthog-analytics` vault bag, degrading silently when absent or unconfigured.
pub async fn open_analytics(
    vault: &Vault,
    admin_workspace: Option<&Uuid7>,
    host: Option<&str>,
) -> Analytics {
    match vault
        .bag::<PostHogAnalyticsKey>(admin_workspace, POSTHOG_VAULT_BAG_NAME)
        .await
    {
        Ok(Ok(key)) => Analytics::resolve(key.0.expose().trim(), host).await,
        Ok(Err(BagFault::Absent)) => Analytics::silent(),
        Ok(Err(fault)) => {
            fault.warn(
                EVENT_POSTHOG_BAG_UNUSABLE,
                POSTHOG_VAULT_BAG_NAME,
                af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
            );
            Analytics::silent()
        }
        Err(err) => {
            let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
            let reason = err.to_string();
            tracing::warn!(
                bag_name = POSTHOG_VAULT_BAG_NAME,
                error_code,
                reason,
                event = EVENT_POSTHOG_BAG_UNUSABLE,
                "failed to read posthog-analytics bag from admin workspace vault; degrading silently"
            );
            Analytics::silent()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use af_crypto::entropy::Entropy;
    use af_crypto::secret::Kek;
    use afd_auth::capability::NoCapabilitySource;

    use super::{PostHogAnalyticsKey, StoredPostHogBag, announce_identity, open_analytics};
    use crate::identity::Capabilities;
    use afd_vault::bag::{Bag as _, BagFault};

    #[test]
    fn an_unconfigured_identity_is_announced_as_a_reduced_surface() {
        af_core::test_util::trace::install_subscriber();
        announce_identity(&Capabilities::Unconfigured(NoCapabilitySource));
    }

    #[test]
    fn posthog_bag_schema_accepts_non_empty_api_key_and_rejects_missing_or_blank() {
        let ok = PostHogAnalyticsKey::from_stored(StoredPostHogBag {
            api_key: Some(af_crypto::secret::SecretString::new(
                "phc_live_123".to_owned(),
            )),
        });
        assert!(ok.is_ok_and(|key| key.0.expose() == "phc_live_123"));

        let missing = PostHogAnalyticsKey::from_stored(StoredPostHogBag { api_key: None });
        assert!(matches!(missing, Err(BagFault::Missing("api_key"))));

        let blank = PostHogAnalyticsKey::from_stored(StoredPostHogBag {
            api_key: Some(af_crypto::secret::SecretString::new("   ".to_owned())),
        });
        assert!(matches!(blank, Err(BagFault::Missing("api_key"))));
    }

    #[tokio::test]
    async fn analytics_without_admin_workspace_degrades_silently() {
        let capture = af_core::test_util::trace::Capture::install();
        let vault = afd_vault::Vault::new(
            afd_db::test_util::unreachable_db(),
            Arc::new(Kek::from_bytes([0x11; 32])),
            Entropy::new(),
        );
        assert!(!open_analytics(&vault, None, None).await.is_reporting());
        let admin = afd_db::test_util::mint_id();
        assert!(
            !open_analytics(&vault, Some(&admin), None)
                .await
                .is_reporting()
        );
        assert!(
            capture
                .events()
                .iter()
                .any(|event| event.field("event") == Some("posthog_analytics_bag_unusable"))
        );
    }
}
