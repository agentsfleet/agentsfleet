//! Open only the credential whose current metadata still equals the admitted snapshot.

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use serde::Deserialize;
use sqlx::PgConnection;

use super::{RegisteredModel, read};
use crate::{
    error::{Result, provider_malformed, provider_secret_missing},
    provider::{Providers, credential},
};

/// The field a registered model credential carries its key under.
const FIELD_API_KEY: &str = "api_key";

#[derive(Deserialize)]
struct Key {
    api_key: SecretString,
}

impl Providers {
    /// Opens an explicitly selected, still-current owner credential in the caller's transaction.
    ///
    /// No pool acquisition, runtime-default fallback or destination is accepted here.
    /// The caller must commit dispatch intent before using the returned key.
    ///
    /// # Errors
    /// Preserves store/decryption failures; stale metadata answers `None`. A
    /// locked row that has vanished breaks the lock's guarantee and is an error.
    pub async fn registered_key(
        &self,
        connection: &mut PgConnection,
        owner: &Uuid7,
        pinned: &RegisteredModel,
    ) -> Result<Option<SecretString>> {
        Ok(self
            .registered_route(connection, owner, pinned)
            .await?
            .map(|route| route.api_key))
    }

    /// [`Self::registered_key`] with the host its saved settings dial, for a
    /// run whose runner makes the model call itself.
    ///
    /// # Errors
    /// As [`Self::registered_key`].
    pub async fn registered_route(
        &self,
        connection: &mut PgConnection,
        owner: &Uuid7,
        pinned: &RegisteredModel,
    ) -> Result<Option<RegisteredRoute>> {
        let Some(registration) = read(connection, owner, &pinned.reference).await? else {
            return Ok(None);
        };
        if registration.model != *pinned {
            return Ok(None);
        }
        let inference_host = registration.inference_host;
        let (workspace, name) = (registration.workspace_id, registration.key_name);
        // `read` took this secret `FOR SHARE` in the caller's transaction, so
        // the row it named is still there to open.
        let opened = self
            .vault()
            .find_on_with_kind(connection, &workspace, &name)
            .await?
            .filter(|opened| {
                matches!(
                    opened.kind,
                    afd_vault::Kind::ProviderKey
                        | afd_vault::Kind::CustomEndpoint
                        | afd_vault::Kind::PlatformKey
                )
            })
            .ok_or_else(provider_secret_missing)?;
        let key: Key = credential(opened.bytes.expose(), FIELD_API_KEY)?;
        if key.api_key.is_empty() {
            return Err(provider_malformed(FIELD_API_KEY));
        }
        Ok(Some(RegisteredRoute {
            api_key: key.api_key,
            inference_host,
        }))
    }
}

/// An owner model's credential and the host it dials. Its `Debug` hides the key.
pub struct RegisteredRoute {
    /// The provider key. Secret: never logged.
    pub api_key: SecretString,
    /// The inference host the model's saved settings route to.
    pub inference_host: Box<str>,
}

impl std::fmt::Debug for RegisteredRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredRoute")
            .field("inference_host", &self.inference_host)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use af_crypto::secret::SecretString;

    use super::RegisteredRoute;

    /// The route renders the host it dials and never its key.
    #[test]
    fn a_registered_route_renders_its_host_and_hides_its_key() {
        let route = RegisteredRoute {
            api_key: SecretString::new("sk-owner-model-key".to_owned()),
            inference_host: "inference.example".into(),
        };
        assert_eq!(
            format!("{route:?}"),
            r#"RegisteredRoute { inference_host: "inference.example", .. }"#
        );
    }
}
