//! The closed vocabulary of platform key names in the system workspace.
//!
//! Every platform key follows `<purpose>-<vendor>` (with `approval-signing`
//! carrying no vendor and `memory-openai` already fitting the rule). All fixed
//! names and purpose prefixes live here so no daemon crate invents a second
//! spelling.

use crate::error::{ErrorKind, Result};
use crate::secret::SecretName;

/// Outbound SMTP relay bag in the system workspace.
pub const MAIL_SMTP: &str = "mail-smtp";

/// Embeddings API key bag for hybrid memory in the system workspace.
pub const MEMORY_OPENAI: &str = "memory-openai";

/// Product analytics bag in the system workspace.
pub const ANALYTICS_POSTHOG: &str = "analytics-posthog";

/// Approval card webhook signing key in the system workspace.
pub const APPROVAL_SIGNING: &str = "approval-signing";

/// Default object storage credential bag for checkpoint blobs.
pub const DEFAULT_STORAGE_CREDENTIAL: &str = "storage-r2";

/// The four fixed platform key names that do not derive from a runtime enum.
pub const FIXED_NAMES: [&str; 4] = [
    MAIL_SMTP,
    MEMORY_OPENAI,
    ANALYTICS_POSTHOG,
    APPROVAL_SIGNING,
];

/// Purpose prefix for connector app registrations (`app-<provider>`).
pub const PREFIX_APP: &str = "app-";

/// Purpose prefix for system-workspace model keys (`model-<provider>`).
///
/// Used only by `provider_key` and `custom_endpoint` rows in the system
/// workspace; `platform_key` rows may not take this prefix.
pub const PREFIX_MODEL: &str = "model-";

/// Purpose prefix for decision-provider keys (`decision-<api>`).
pub const PREFIX_DECISION: &str = "decision-";

/// Purpose prefix for web search vendor keys (`search-<vendor>`).
pub const PREFIX_SEARCH: &str = "search-";

/// Purpose prefix for object storage credentials (`storage-<slug>`).
pub const PREFIX_STORAGE: &str = "storage-";

/// Builds the connector app registration bag name for `provider_id`.
#[must_use]
pub fn app_key(provider_id: &str) -> String {
    format!("{PREFIX_APP}{provider_id}")
}

/// Builds the system-workspace model key name for `provider`.
#[must_use]
pub fn model_key(provider: &str) -> String {
    format!("{PREFIX_MODEL}{provider}")
}

/// Builds the decision-provider bag name for `api`.
#[must_use]
pub fn decision_key(api: &str) -> String {
    format!("{PREFIX_DECISION}{api}")
}

/// Builds the web search vendor bag name for `vendor`.
#[must_use]
pub fn search_key(vendor: &str) -> String {
    format!("{PREFIX_SEARCH}{vendor}")
}

/// Whether `raw` is a valid `storage-<slug>` platform key name.
#[must_use]
pub fn is_storage_name(raw: &str) -> bool {
    let Some(suffix) = raw.strip_prefix(PREFIX_STORAGE) else {
        return false;
    };
    !suffix.is_empty() && SecretName::parse(raw).is_ok()
}

/// A validated platform key name for a `platform_key` row in the system workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlatformName(SecretName);

impl PlatformName {
    /// Parses a name that matches the structural platform-key naming rule:
    /// one of [`FIXED_NAMES`] or a non-model purpose prefix (`app-`, `decision-`,
    /// `search-`, `storage-`) followed by a non-empty slug suffix.
    ///
    /// # Errors
    /// Returns `PlatformNameInvalid` if `raw` does not follow the platform-key
    /// naming rule.
    pub fn parse_structural(raw: &str) -> Result<Self> {
        let Ok(name) = SecretName::parse(raw) else {
            return Err(ErrorKind::PlatformNameInvalid.into());
        };
        if is_structural_platform_key(name.as_str()) {
            Ok(Self(name))
        } else {
            Err(ErrorKind::PlatformNameInvalid.into())
        }
    }

    /// Parses a name against the closed set of platform keys known to this
    /// daemon: [`FIXED_NAMES`], `app-<id>` for every connector provider,
    /// `decision-<id>` for every decision API, `search-<id>` for every web
    /// search vendor, and the configured `storage-<slug>` credential name.
    ///
    /// # Errors
    /// Returns `PlatformNameInvalid` if `raw` is not in the closed list.
    pub fn parse_known(
        raw: &str,
        connector_providers: &[&str],
        decision_apis: &[&str],
        search_vendors: &[&str],
        storage_credential_name: Option<&str>,
    ) -> Result<Self> {
        let Ok(name) = SecretName::parse(raw) else {
            return Err(ErrorKind::PlatformNameInvalid.into());
        };
        let candidate = name.as_str();
        let in_fixed = FIXED_NAMES.contains(&candidate);
        let in_apps = candidate
            .strip_prefix(PREFIX_APP)
            .is_some_and(|suffix| connector_providers.contains(&suffix));
        let in_decisions = candidate
            .strip_prefix(PREFIX_DECISION)
            .is_some_and(|suffix| decision_apis.contains(&suffix));
        let in_search = candidate
            .strip_prefix(PREFIX_SEARCH)
            .is_some_and(|suffix| search_vendors.contains(&suffix));
        let in_storage = storage_credential_name
            .is_some_and(|configured| is_storage_name(configured) && candidate == configured);

        if in_fixed || in_apps || in_decisions || in_search || in_storage {
            Ok(Self(name))
        } else {
            Err(ErrorKind::PlatformNameInvalid.into())
        }
    }

    /// Parses a configured `[checkpoint.storage] credential_name` (`storage-<slug>`).
    ///
    /// # Errors
    /// Returns `PlatformNameInvalid` if `raw` is not `storage-` followed by a
    /// non-empty slug suffix within the secret-name bound.
    pub fn parse_storage(raw: &str) -> Result<Self> {
        if !is_storage_name(raw) {
            return Err(ErrorKind::PlatformNameInvalid.into());
        }
        let Ok(name) = SecretName::parse(raw) else {
            return Err(ErrorKind::PlatformNameInvalid.into());
        };
        Ok(Self(name))
    }

    /// The underlying [`SecretName`].
    #[must_use]
    pub const fn as_secret_name(&self) -> &SecretName {
        &self.0
    }

    /// The name as `&str`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

fn is_structural_platform_key(name: &str) -> bool {
    if FIXED_NAMES.contains(&name) {
        return true;
    }
    [PREFIX_APP, PREFIX_DECISION, PREFIX_SEARCH, PREFIX_STORAGE]
        .into_iter()
        .any(|prefix| name.strip_prefix(prefix).is_some_and(|s| !s.is_empty()))
}

#[cfg(test)]
mod tests;
