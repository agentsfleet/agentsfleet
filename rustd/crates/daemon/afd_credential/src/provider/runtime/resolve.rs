//! Runtime opens the exact owner reference the fleet's `model_ref` names.

use af_core::id::Uuid7;
use afd_billing::Posture;
use sqlx::Connection as _;

use super::super::registered::{CONTEXT, read};
use super::project;
use crate::{
    error::{Result, provider_secret_missing, query},
    provider::cache::{Observed, PlatformKeyKey},
    provider::{PLATFORM_MODEL_REF, Providers, Resolved, managed, vetted},
};

impl Providers {
    /// Resolves a saved reference without consulting the caller's account default.
    ///
    /// # Errors
    /// Missing references, invalid stored credentials and datastore failures are preserved.
    pub async fn resolve_reference(&self, owner: &Uuid7, reference: &str) -> Result<Resolved> {
        self.resolve_read(owner, reference)
            .await
            .map(|(resolved, _observed)| resolved)
    }

    /// [`Self::resolve_reference`], answered from the platform key cache when
    /// `observed` — the witnesses the caller's assignment statement read — names a
    /// held entry.
    ///
    /// Only the platform reference is cached; a tenant entry is read every
    /// time. A miss resolves and holds the result under the witnesses its own
    /// read returned, so a change between the assignment and this read is cached as
    /// the newer resolution, never the older.
    ///
    /// # Errors
    /// As [`Self::resolve_reference`].
    pub async fn resolve_observed(
        &self,
        owner: &Uuid7,
        reference: &str,
        observed: Option<&PlatformKeyKey>,
    ) -> Result<Resolved> {
        let cached = reference == PLATFORM_MODEL_REF && observed.is_some();
        if let Some(key) = observed.filter(|_| cached)
            && let Some(held) = self.platform_keys().get(key).await
        {
            return Ok(held);
        }
        // The cache frees an expired entry only inside its own calls, and an assignment
        // that names no witnesses (a deactivated default, a tenant's own key)
        // never calls it: sweep before every read, so a replaced key's plaintext
        // leaves memory while the replica resolves keys at all.
        self.platform_keys().sweep().await;
        // Taken before the read: the price window's span is measured after it,
        // so counting the span from here can only end the entry early.
        let started = self.platform_keys().now();
        let (resolved, read) = self.resolve_read(owner, reference).await?;
        if cached && let Some(read) = read {
            self.platform_keys()
                .insert(read, started, resolved.clone())
                .await;
        }
        Ok(resolved)
    }

    /// What a platform read observes now, for a test to compare with what the
    /// run assignment read beside the thread.
    ///
    /// # Errors
    /// As [`Self::resolve_reference`], for the statements before the credential
    /// is opened.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn observe_platform(&self, owner: &Uuid7) -> Result<Option<Observed>> {
        let mut connection = self.pool().acquire().await?;
        Ok(read(&mut connection, owner, PLATFORM_MODEL_REF)
            .await?
            .and_then(|registration| registration.observed))
    }

    /// The resolution, and what its platform read observed.
    async fn resolve_read(
        &self,
        owner: &Uuid7,
        reference: &str,
    ) -> Result<(Resolved, Option<Observed>)> {
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT))?;
        let registration = read(&mut tx, owner, reference)
            .await?
            .ok_or_else(provider_secret_missing)?;
        let observed = registration.observed.clone();
        let (workspace, name) = (registration.workspace_id, registration.key_name);
        let model = project(registration.model).ok_or_else(provider_secret_missing)?;
        let opened = self
            .vault()
            .find_on_with_kind(&mut tx, &workspace, &name)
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
        let credential = vetted::vet(opened.bytes.expose())?;
        let api_key = managed::bearer(credential.api_key)?;
        tx.commit().await.map_err(query(CONTEXT))?;
        let endpoint = Some(super::super::Dialled {
            base_url: model.inference.base_url.as_str().into(),
            inference_host: registration.inference_host,
        });
        let mut resolved = Resolved::new(
            if reference == PLATFORM_MODEL_REF {
                Posture::Platform
            } else {
                Posture::SelfManaged
            },
            model.provider.into(),
            model.model.into(),
            model.context_cap_tokens,
            endpoint,
            api_key,
        )
        .with_inference(model.inference);
        resolved.configured_effort = model.configured_effort;
        Ok((resolved, observed))
    }
}
