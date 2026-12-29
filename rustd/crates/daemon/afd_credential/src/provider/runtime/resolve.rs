//! Runtime opens the exact owner reference the fleet's `model_ref` names.

use af_core::id::Uuid7;
use afd_billing::Posture;
use afd_vault::{Kind, StoredEnvelope};

use super::super::registered::{CONTEXT, RegisteredRow};
use super::project;
use super::sql;
use crate::{
    error::{Result, provider_secret_missing, query},
    provider::cache::{Observed, PlatformKeyKey},
    provider::{PLATFORM_MODEL_REF, Providers, Resolved, managed, vetted},
};

/// One [`sql::RESOLVE_ENTRY`] or [`sql::RESOLVE_PLATFORM`] row: the non-secret
/// registration metadata paired with the secret's kind and sealed envelope from
/// the same MVCC snapshot.
#[derive(sqlx::FromRow)]
struct ResolvedRow {
    #[sqlx(flatten)]
    registered: RegisteredRow,
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: StoredEnvelope,
}

const fn is_provider_kind(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::ProviderKey | Kind::CustomEndpoint | Kind::PlatformKey
    )
}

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
        Ok(
            super::super::registered::read(&mut connection, owner, PLATFORM_MODEL_REF)
                .await?
                .and_then(|registration| registration.observed),
        )
    }

    /// The resolution, and what its platform read observed.
    ///
    /// Executes one lock-free autocommit MVCC statement so catalogue revision,
    /// pricing, metadata, and ciphertext come from one consistent snapshot with
    /// zero transaction-control or `FOR SHARE` round trips.
    async fn resolve_read(
        &self,
        owner: &Uuid7,
        reference: &str,
    ) -> Result<(Resolved, Option<Observed>)> {
        // An entry is named by its id, a UUIDv7: any other reference names none.
        let entry = if reference == PLATFORM_MODEL_REF {
            None
        } else {
            let Ok(entry) = Uuid7::parse(reference) else {
                return Err(provider_secret_missing());
            };
            Some(entry)
        };
        let mut connection = self.pool().acquire().await?;
        let row = entry
            .as_ref()
            .map_or_else(
                || {
                    sqlx::query_as::<_, ResolvedRow>(sql::RESOLVE_PLATFORM)
                        .bind(owner)
                        .bind(afd_billing::nanos::MS_PER_SEC)
                },
                |entry| {
                    sqlx::query_as::<_, ResolvedRow>(sql::RESOLVE_ENTRY)
                        .bind(owner)
                        .bind(entry)
                },
            )
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT))?
            .ok_or_else(provider_secret_missing)?;
        drop(connection);
        self.decode_resolved(row, reference)
    }

    fn decode_resolved(
        &self,
        row: ResolvedRow,
        reference: &str,
    ) -> Result<(Resolved, Option<Observed>)> {
        let ResolvedRow {
            registered,
            meta_kind,
            envelope,
        } = row;
        let registration = registered
            .into_registration(reference)
            .ok_or_else(provider_secret_missing)?;
        let observed = registration.observed;
        let (workspace, name) = (registration.workspace_id, registration.key_name);
        let model = project(registration.model).ok_or_else(provider_secret_missing)?;
        let opened = self
            .vault()
            .open_stored_if_kind(envelope, &workspace, &name, &meta_kind, is_provider_kind)?
            .ok_or_else(provider_secret_missing)?;
        let credential = vetted::vet(opened.bytes.expose())?;
        let api_key = managed::bearer(credential.api_key)?;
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
