//! The platform app credentials one connector spends, from the deployment's
//! own vault.
//!
//! # One OAuth app per connector, serving every tenant
//!
//! A connector's `client_id`/`client_secret` pair belongs to whoever RUNS this
//! deployment, not to the workspace doing the connecting — so it is read from
//! the admin workspace under `app-<provider>` rather than from the tenant's.
//! The key is built in exactly one place (RULE UFS): [`Provider::app_key`].
//!
//! # Slack's signing secret lives in the same bag, and that is why this is one module
//!
//! The Slack events ingress verifies a request signature against a secret that
//! is a FIELD of this same document — so the read is one read with two callers,
//! and splitting them would be two vault opens for one row and two places for
//! the key name to drift.
//!
//! # Every unusable shape is `Ok(None)`
//!
//! No bag, a body that is not an object, an absent field, a field that is not a
//! string, an empty string: all of them are "this deployment has not configured
//! this connector", which is `UZ-APP-001` one layer up and never a connect
//! attempted with an empty secret. `afd_ingress::secret` fails closed the same
//! way and for the same reason.

use std::collections::BTreeSet;

use af_core::error_code;
use af_core::id::Uuid7;
use af_crypto::secret::{SecretBytes, SecretString};
use afd_vault::Vault;
use afd_vault::bag::{Bag, BagFault, filled, secret, usable};
use serde::Deserialize;

use crate::error::Result;
use crate::exchange::AppCredentials;
use crate::provider::Provider;
use crate::registry::Archetype;
use crate::registry::catalogue::ClientAuth;

/// The bag's field holding the public half of the OAuth app.
const FIELD_CLIENT_ID: &str = "client_id";

/// The bag's field holding the half that proves this deployment owns the app.
const FIELD_CLIENT_SECRET: &str = "client_secret";

/// The bag's field holding what a provider signs its deliveries with.
///
/// Slack's today. Stored beside the OAuth pair rather than under a key of its
/// own because it is the same app: one registration at the vendor produces all
/// three, and an operator vaulting them separately is an operator who can
/// rotate half of an app.
const FIELD_SIGNING_SECRET: &str = "signing_secret";

/// The bag's field holding a subscription provider's application token.
const FIELD_TOKEN: &str = "token";

/// The bag's field holding a subscription provider's subscription code.
const FIELD_SUBSCRIPTION_CODE: &str = "subscription_code";

/// The platform app credentials one subscription connector spends.
#[derive(Debug)]
pub struct SubscriptionCredentials {
    /// Application token sent to the vendor's notification and validation APIs.
    pub token: SecretString,
    /// Subscription code appended to the vendor's subscribe URL.
    pub subscription_code: String,
}

/// This deployment's own connector app credentials.
///
/// Holds the KEY-bearing half of the vault: an app secret has to be opened to
/// be spent at the vendor, which is the same exception
/// [`afd_vault::Vault::load`] documents for the signature path.
///
/// Cheap to clone — [`Vault`] holds its key behind an `Arc`.
#[derive(Debug, Clone)]
pub struct PlatformApp {
    /// Where the `app-<provider>` bags are sealed.
    vault: Vault,
}

impl PlatformApp {
    /// Binds the reader to an already-opened vault.
    #[must_use]
    pub const fn new(vault: Vault) -> Self {
        Self { vault }
    }

    /// The OAuth app credentials this deployment connects `provider` with.
    ///
    /// `Ok(None)` when this deployment has configured no app for it — see the
    /// module note on why every unusable shape is one answer.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open. Neither is the person's fault and neither is told to them.
    pub async fn credentials(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> Result<Option<AppCredentials>> {
        let key = provider.app_key();
        let read = self.vault.bag::<ProviderApp>(Some(admin), &key).await?;
        Ok(unusable(
            read.and_then(|app| app.usable_for(provider)),
            &key,
        ))
    }

    /// What `provider` signs its deliveries to this deployment with.
    ///
    /// # Errors
    /// As [`Self::credentials`].
    pub async fn signing_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SecretBytes>> {
        let key = provider.app_key();
        let read = self.vault.bag::<SigningSecret>(Some(admin), &key).await?;
        Ok(unusable(read, &key).map(|found| found.0))
    }

    /// The subscription app credentials this deployment connects `provider` with.
    ///
    /// Returns `Ok(None)` when absent or missing either `token` or
    /// `subscription_code`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open.
    pub async fn subscription_credentials(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SubscriptionCredentials>> {
        let key = provider.app_key();
        let read = self.vault.bag::<SubscriptionApp>(Some(admin), &key).await?;
        Ok(unusable(read, &key).map(|found| found.0))
    }

    /// As [`Self::subscription_credentials`], on a caller-held connection.
    pub(crate) async fn subscription_credentials_on(
        &self,
        connection: &mut sqlx::PgConnection,
        admin: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SubscriptionCredentials>> {
        let key = provider.app_key();
        let read = self
            .vault
            .bag_on::<SubscriptionApp>(connection, admin, &key)
            .await?;
        Ok(unusable(read, &key).map(|found| found.0))
    }

    /// Which of `providers` this deployment has configured an app for.
    ///
    /// For OAuth and `AppInstall` providers, presence of `app-<provider>` answers
    /// `configured` without decrypting. For subscription providers (Pushover),
    /// both `token` and `subscription_code` must be present and non-empty so an
    /// incomplete bag reports `configured: false`.
    ///
    /// A deployment with no admin workspace holds no apps, which is why the
    /// caller passes an `Option` and gets an empty set rather than a refusal:
    /// every provider then reads as not configured, which is exactly true.
    ///
    /// # Errors
    /// Reports a datastore that would not answer or an unreadable subscription envelope.
    pub async fn provisioned(
        &self,
        admin: Option<&Uuid7>,
        providers: &[Provider],
    ) -> Result<BTreeSet<Provider>> {
        let Some(admin) = admin else {
            return Ok(BTreeSet::new());
        };
        let stored = platform_key_names(self.vault.directory().list(admin).await?);
        let mut ready = BTreeSet::new();
        for provider in providers.iter().copied() {
            if !stored.contains(&provider.app_key()) {
                continue;
            }
            if provider.archetype() == Archetype::Subscription
                && self
                    .subscription_credentials(admin, provider)
                    .await?
                    .is_none()
            {
                continue;
            }
            ready.insert(provider);
        }
        Ok(ready)
    }

    /// As [`Self::provisioned`], on a caller-held connection.
    pub(crate) async fn provisioned_on(
        &self,
        connection: &mut sqlx::PgConnection,
        admin: Option<&Uuid7>,
        providers: &[Provider],
    ) -> Result<BTreeSet<Provider>> {
        let Some(admin) = admin else {
            return Ok(BTreeSet::new());
        };
        let stored = platform_key_names(self.vault.directory().list_on(connection, admin).await?);
        let mut ready = BTreeSet::new();
        for provider in providers.iter().copied() {
            if !stored.contains(&provider.app_key()) {
                continue;
            }
            if provider.archetype() == Archetype::Subscription
                && self
                    .subscription_credentials_on(connection, admin, provider)
                    .await?
                    .is_none()
            {
                continue;
            }
            ready.insert(provider);
        }
        Ok(ready)
    }
}

fn platform_key_names(secrets: Vec<afd_vault::SecretSummary>) -> BTreeSet<String> {
    secrets
        .into_iter()
        .filter(|secret| secret.kind() == Some(afd_vault::Kind::PlatformKey))
        .map(|secret| secret.name)
        .collect()
}

/// An app bag that exists and cannot be used leaves a line saying why; the
/// connector it belongs to is then unconfigured.
const EVENT_APP_UNUSABLE: &str = "app_credentials_unusable";

/// A bag read down to its value, with a line for one that exists and fails its
/// schema.
fn unusable<B>(read: core::result::Result<B, BagFault>, key: &str) -> Option<B> {
    let error_code = error_code::APP_NOT_CONFIGURED.as_str();
    usable(read, key, EVENT_APP_UNUSABLE, error_code)
}

/// The OAuth half of an `app-<provider>` bag as stored. Each reader decodes only
/// its own fields, so a malformed field of the other half cannot fail it.
#[derive(Deserialize)]
struct StoredOauth {
    client_id: Option<String>,
    client_secret: Option<SecretString>,
}

/// Slack's signing secret, the half of the bag the events ingress reads.
#[derive(Deserialize)]
struct StoredSigning {
    signing_secret: Option<SecretString>,
}

/// The OAuth client an `app-<provider>` bag holds.
struct ProviderApp(AppCredentials);

impl ProviderApp {
    /// The client `provider` is connected with. Only a public one, which its
    /// vendor issues no secret for, may lack a secret.
    fn usable_for(self, provider: Provider) -> core::result::Result<AppCredentials, BagFault> {
        let public = provider
            .hosted()
            .is_some_and(|app| app.client_auth == ClientAuth::None);
        (public || self.0.client_secret.is_some())
            .then_some(self.0)
            .ok_or(BagFault::Missing(FIELD_CLIENT_SECRET))
    }
}

impl Bag for ProviderApp {
    type Stored = StoredOauth;

    fn from_stored(stored: StoredOauth) -> core::result::Result<Self, BagFault> {
        Ok(Self(AppCredentials {
            client_id: filled(stored.client_id, FIELD_CLIENT_ID)?,
            client_secret: secret(stored.client_secret, FIELD_CLIENT_SECRET)
                .ok()
                .map(|found| bytes(&found)),
        }))
    }
}

/// What a provider signs its deliveries to this deployment with.
struct SigningSecret(SecretBytes);

impl Bag for SigningSecret {
    type Stored = StoredSigning;

    fn from_stored(stored: StoredSigning) -> core::result::Result<Self, BagFault> {
        secret(stored.signing_secret, FIELD_SIGNING_SECRET).map(|found| Self(bytes(&found)))
    }
}

/// A subscription connector's platform app bag (`app-pushover`).
#[derive(Deserialize)]
struct StoredSubscription {
    token: Option<SecretString>,
    subscription_code: Option<String>,
}

/// The validated subscription pair an `app-pushover` bag holds.
struct SubscriptionApp(SubscriptionCredentials);

impl Bag for SubscriptionApp {
    type Stored = StoredSubscription;

    fn from_stored(stored: StoredSubscription) -> core::result::Result<Self, BagFault> {
        let token = secret(stored.token, FIELD_TOKEN)?;
        let subscription_code = filled(stored.subscription_code, FIELD_SUBSCRIPTION_CODE)?;
        if !crate::subscription::is_valid_code(&subscription_code) {
            return Err(BagFault::Unparsed(FIELD_SUBSCRIPTION_CODE));
        }
        Ok(Self(SubscriptionCredentials {
            token,
            subscription_code,
        }))
    }
}

/// A secret field as the zeroing bytes the exchange and the signature wall take.
fn bytes(value: &SecretString) -> SecretBytes {
    SecretBytes::new(value.expose().as_bytes().to_vec())
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
