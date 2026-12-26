//! Read and listing queries for organization-scoped secrets in `vault.tenant_secrets`.

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use sqlx::PgConnection;

use super::{TenantEnvelopeRow, TenantNamedRow, TenantSharedRow};
use crate::error::{Result, query};
use crate::locked::Generation;
use crate::projection::Kind;
use crate::{OpenedSecret, Vault};

const SELECT_TENANT_SECRET_ENVELOPE: &str = include_str!("sql/select_tenant_secret_envelope.sql");
const SELECT_TENANT_SHARED_GENERATIONS: &str =
    include_str!("sql/select_tenant_shared_generations.sql");
const SELECT_TENANT_SECRET_NAMES_BY_KIND: &str =
    include_str!("sql/select_tenant_secret_names_by_kind.sql");
const SELECT_TENANT_SECRET_EXISTS: &str = include_str!("sql/select_tenant_secret_exists.sql");
const SELECT_TENANT_NAMED_ENVELOPES: &str = include_str!("sql/select_tenant_named_envelopes.sql");

const CONTEXT_LOAD: &str = "open an organization secret";
const CONTEXT_SHARED: &str = "open organization secrets under a share lock";
const CONTEXT_LIST: &str = "list organization secret names";
const CONTEXT_EXISTS: &str = "check organization secret presence";

impl Vault {
    /// Opens an organization-scoped secret by `(tenant, key_name)`.
    ///
    /// # Errors
    /// Reports datastore, malformed-envelope, or AEAD failures.
    pub async fn tenant_load_with_kind(
        &self,
        tenant: &Uuid7,
        key_name: &str,
    ) -> Result<Option<OpenedSecret>> {
        let mut connection = self.directory.database.acquire().await?;
        self.tenant_load_on_with_kind(connection.as_mut(), tenant, key_name)
            .await
    }

    /// As [`Self::tenant_load_with_kind`], on a caller-held connection.
    ///
    /// # Errors
    /// As [`Self::tenant_load_with_kind`].
    pub async fn tenant_load_on_with_kind(
        &self,
        connection: &mut PgConnection,
        tenant: &Uuid7,
        key_name: &str,
    ) -> Result<Option<OpenedSecret>> {
        let row = sqlx::query_as::<_, TenantEnvelopeRow>(SELECT_TENANT_SECRET_ENVELOPE)
            .bind(tenant)
            .bind(key_name)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let Some(kind) = Kind::parse(&row.meta_kind) else {
            let (error_code, stored, event) = (
                af_core::error_code::VAULT_DATA_INVALID.as_str(),
                row.meta_kind.as_str(),
                "tenant_secret_unplaceable_refused",
            );
            tracing::warn!(error_code, key_name, stored, event);
            return Ok(None);
        };
        let envelope = row.envelope.into_envelope()?;
        let aad = Aad::tenant_secret(tenant.as_str(), key_name, envelope.kek_version());
        let bytes = envelope.open(&self.kek, &aad)?;
        Ok(Some(OpenedSecret { kind, bytes }))
    }

    /// Opens a bounded batch of organization secrets on a freshly acquired connection.
    ///
    /// # Errors
    /// Reports datastore, malformed-envelope, or AEAD failures.
    pub async fn tenant_load_many_with_kind(
        &self,
        tenant: &Uuid7,
        names: &[String],
    ) -> Result<std::collections::BTreeMap<String, OpenedSecret>> {
        if names.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        let mut connection = self.directory.database.acquire().await?;
        self.tenant_load_many_on_with_kind(connection.as_mut(), tenant, names)
            .await
    }

    /// Opens a bounded batch of organization secrets on a caller-held connection.
    ///
    /// # Errors
    /// Reports datastore, malformed-envelope, or AEAD failures.
    pub async fn tenant_load_many_on_with_kind(
        &self,
        connection: &mut PgConnection,
        tenant: &Uuid7,
        names: &[String],
    ) -> Result<std::collections::BTreeMap<String, OpenedSecret>> {
        if names.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        let rows = sqlx::query_as::<_, TenantNamedRow>(SELECT_TENANT_NAMED_ENVELOPES)
            .bind(tenant)
            .bind(names)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        let mut out = std::collections::BTreeMap::new();
        for row in rows {
            let Some(kind) = Kind::parse(&row.meta_kind) else {
                let (error_code, name, stored, event) = (
                    af_core::error_code::VAULT_DATA_INVALID.as_str(),
                    row.key_name.as_str(),
                    row.meta_kind.as_str(),
                    "tenant_secret_unplaceable_refused",
                );
                tracing::warn!(error_code, name, stored, event);
                continue;
            };
            let envelope = row.envelope.into_envelope()?;
            let aad = Aad::tenant_secret(tenant.as_str(), &row.key_name, envelope.kek_version());
            let bytes = envelope.open(&self.kek, &aad)?;
            out.insert(row.key_name, OpenedSecret { kind, bytes });
        }
        Ok(out)
    }

    /// Opens `names` in `tenant` under a share lock on the caller's transaction.
    ///
    /// # Errors
    /// Reports SQL, malformed-envelope, or AEAD failures.
    pub async fn tenant_open_shared_on(
        &self,
        connection: &mut PgConnection,
        tenant: &Uuid7,
        names: &[String],
    ) -> Result<Vec<Generation>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query_as::<_, TenantSharedRow>(SELECT_TENANT_SHARED_GENERATIONS)
            .bind(tenant)
            .bind(names)
            .fetch_all(connection)
            .await
            .map_err(query(CONTEXT_SHARED))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(kind) = Kind::parse(&row.meta_kind) else {
                let (error_code, name, stored, event) = (
                    af_core::error_code::VAULT_DATA_INVALID.as_str(),
                    row.key_name.as_str(),
                    row.meta_kind.as_str(),
                    "tenant_secret_unplaceable_refused",
                );
                tracing::warn!(error_code, name, stored, event);
                continue;
            };
            let envelope = row.envelope.into_envelope()?;
            let aad = Aad::tenant_secret(tenant.as_str(), &row.key_name, envelope.kek_version());
            let plaintext = envelope.open(&self.kek, &aad)?;
            out.push(Generation {
                name: row.key_name,
                kind,
                plaintext,
                generation: row.resolution_version,
            });
        }
        Ok(out)
    }

    /// Lists organization secret `key_name`s for `kind` without decrypting.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub async fn tenant_list_names_by_kind(
        &self,
        tenant: &Uuid7,
        kind: Kind,
    ) -> Result<Vec<String>> {
        let mut connection = self.directory.database.acquire().await?;
        self.tenant_list_names_by_kind_on(connection.as_mut(), tenant, kind)
            .await
    }

    /// As [`Self::tenant_list_names_by_kind`], on a caller-held connection.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub async fn tenant_list_names_by_kind_on(
        &self,
        connection: &mut PgConnection,
        tenant: &Uuid7,
        kind: Kind,
    ) -> Result<Vec<String>> {
        sqlx::query_scalar(SELECT_TENANT_SECRET_NAMES_BY_KIND)
            .bind(tenant)
            .bind(kind.as_str())
            .fetch_all(connection)
            .await
            .map_err(query(CONTEXT_LIST))
    }

    /// Zero-decrypt check for whether `(tenant, key_name, kind)` exists.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub async fn tenant_exists_with_kind(
        &self,
        tenant: &Uuid7,
        key_name: &str,
        kind: Kind,
    ) -> Result<bool> {
        let mut connection = self.directory.database.acquire().await?;
        self.tenant_exists_with_kind_on(connection.as_mut(), tenant, key_name, kind)
            .await
    }

    /// As [`Self::tenant_exists_with_kind`], on a caller-held connection.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub async fn tenant_exists_with_kind_on(
        &self,
        connection: &mut PgConnection,
        tenant: &Uuid7,
        key_name: &str,
        kind: Kind,
    ) -> Result<bool> {
        sqlx::query_scalar(SELECT_TENANT_SECRET_EXISTS)
            .bind(tenant)
            .bind(key_name)
            .bind(kind.as_str())
            .fetch_one(connection)
            .await
            .map_err(query(CONTEXT_EXISTS))
    }
}
