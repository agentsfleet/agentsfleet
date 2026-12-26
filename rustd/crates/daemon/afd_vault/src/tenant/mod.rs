//! Organization-scoped secrets in `vault.tenant_secrets`.
//!
//! Stores connected-app OAuth credentials (`Kind::Connection`), org webhook
//! secrets (`Kind::WebhookSecret`), and custom remote MCP server inline tokens
//! (`Kind::McpToken`).
//!
//! Every row seals under [`Aad::tenant_secret`] (`\0agentsfleet.tenant-secret.v1\0`),
//! cryptographically separate from workspace rows in `vault.secrets`.

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::secret::SecretBytes;
use jiff::Timestamp;
use sqlx::{Acquire as _, PgConnection, Transaction};

use crate::error::{ErrorKind, Result, query};
use crate::locked::{Generation, Rewritten};
use crate::projection::Kind;
use crate::secret::SecretBody;
use crate::{OpenedSecret, StoredEnvelope, Vault};

const UPSERT_TENANT_SECRET: &str = include_str!("sql/upsert_tenant_secret.sql");
const DELETE_TENANT_SECRET: &str = include_str!("sql/delete_tenant_secret.sql");
const SELECT_TENANT_SECRET_ENVELOPE: &str = include_str!("sql/select_tenant_secret_envelope.sql");
const LOCK_TENANT_SECRET_ENVELOPE: &str = include_str!("sql/lock_tenant_secret_envelope.sql");
const UPDATE_TENANT_SECRET: &str = include_str!("sql/update_tenant_secret.sql");
const SELECT_TENANT_SHARED_GENERATIONS: &str =
    include_str!("sql/select_tenant_shared_generations.sql");
const SELECT_TENANT_SECRET_NAMES_BY_KIND: &str =
    include_str!("sql/select_tenant_secret_names_by_kind.sql");
const SELECT_TENANT_SECRET_EXISTS: &str = include_str!("sql/select_tenant_secret_exists.sql");
const SELECT_TENANT_NAMED_ENVELOPES: &str = include_str!("sql/select_tenant_named_envelopes.sql");

const CONTEXT_UPSERT: &str = "upsert an organization secret";
const CONTEXT_DELETE: &str = "delete an organization secret";
const CONTEXT_LOAD: &str = "open an organization secret";
const CONTEXT_REWRITE: &str = "rewrite an organization secret";
const CONTEXT_SHARED: &str = "open organization secrets under a share lock";
const CONTEXT_LIST: &str = "list organization secret names";
const CONTEXT_EXISTS: &str = "check organization secret presence";

/// Prefix for custom MCP server inline token keys in `vault.tenant_secrets`.
pub const MCP_TOKEN_KEY_PREFIX: &str = "mcp:";

/// Builds the internal `vault.tenant_secrets.key_name` for a custom MCP server.
#[must_use]
pub fn mcp_token_key(server_id: &Uuid7) -> String {
    format!("{MCP_TOKEN_KEY_PREFIX}{}", server_id.as_str())
}

#[derive(sqlx::FromRow)]
struct TenantEnvelopeRow {
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: StoredEnvelope,
}

#[derive(sqlx::FromRow)]
struct TenantNamedRow {
    key_name: String,
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: StoredEnvelope,
}

#[derive(sqlx::FromRow)]
struct TenantSharedRow {
    key_name: String,
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: StoredEnvelope,
    resolution_version: String,
}

impl Vault {
    /// Seals and upserts an organization-scoped secret inside a caller transaction,
    /// recording `access_saved` notices for fleets consuming the connection.
    ///
    /// # Errors
    /// Reports sealing or datastore failures.
    pub async fn tenant_upsert_in(
        &self,
        transaction: &mut Transaction<'_, sqlx::Postgres>,
        tenant: &Uuid7,
        key_name: &str,
        body: &SecretBody,
        now: Timestamp,
    ) -> Result<afd_turns::view::activity::Announcement> {
        let envelope = self.sealer.seal(
            &self.kek,
            &Aad::tenant_secret_current(tenant.as_str(), key_name),
            body.plaintext(),
        )?;
        let id = self.entropy.uuid7(now)?;
        sqlx::query(UPSERT_TENANT_SECRET)
            .bind(id)
            .bind(tenant)
            .bind(key_name)
            .bind(envelope.wrapped_dek())
            .bind(envelope.dek_nonce().as_slice())
            .bind(envelope.dek_tag().as_slice())
            .bind(envelope.payload_nonce().as_slice())
            .bind(envelope.payload_ciphertext())
            .bind(envelope.payload_tag().as_slice())
            .bind(envelope.kek_version())
            .bind(body.kind().as_str())
            .execute(&mut **transaction)
            .await
            .map_err(query(CONTEXT_UPSERT))?;
        let fleets = match body.kind() {
            Kind::Connection => afd_turns::view::activity::record_tenant_access_on(
                transaction,
                tenant,
                key_name,
                true,
            )
            .await
            .map_err(query(CONTEXT_UPSERT))?,
            Kind::WebhookSecret => afd_turns::view::activity::record_tenant_access_on(
                transaction,
                tenant,
                key_name,
                false,
            )
            .await
            .map_err(query(CONTEXT_UPSERT))?,
            Kind::CustomSecret
            | Kind::ProviderKey
            | Kind::CustomEndpoint
            | Kind::PlatformKey
            | Kind::EncryptionKey
            | Kind::McpToken => afd_turns::view::activity::Announcement::default(),
        };
        Ok(fleets)
    }

    /// Seals and upserts an organization-scoped secret in its own transaction.
    ///
    /// # Errors
    /// Reports sealing or datastore failures.
    pub async fn tenant_upsert(
        &self,
        tenant: &Uuid7,
        key_name: &str,
        body: &SecretBody,
        now: Timestamp,
    ) -> Result<()> {
        let mut transaction = self.begin().await?;
        let fleets = self
            .tenant_upsert_in(&mut transaction, tenant, key_name, body, now)
            .await?;
        self.commit_activity(transaction, fleets)
            .await
            .map_err(query(CONTEXT_UPSERT))?;
        Ok(())
    }

    /// Deletes an organization-scoped secret inside a caller transaction.
    /// Returns whether a row was removed.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub async fn tenant_delete_in(
        &self,
        transaction: &mut Transaction<'_, sqlx::Postgres>,
        tenant: &Uuid7,
        key_name: &str,
    ) -> Result<bool> {
        let result = sqlx::query(DELETE_TENANT_SECRET)
            .bind(tenant)
            .bind(key_name)
            .execute(&mut **transaction)
            .await
            .map_err(query(CONTEXT_DELETE))?;
        Ok(result.rows_affected() > 0)
    }

    /// Deletes an organization-scoped secret.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub async fn tenant_delete(&self, tenant: &Uuid7, key_name: &str) -> Result<bool> {
        let mut connection = self.directory.database.acquire().await?;
        let result = sqlx::query(DELETE_TENANT_SECRET)
            .bind(tenant)
            .bind(key_name)
            .execute(connection.as_mut())
            .await
            .map_err(query(CONTEXT_DELETE))?;
        Ok(result.rows_affected() > 0)
    }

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

    /// Rewrites an organization-scoped secret in place under its `FOR UPDATE` row lock.
    ///
    /// # Errors
    /// Reports datastore, envelope, unplaceable-kind, or kind-mismatch errors.
    pub async fn tenant_rewrite<E>(
        &self,
        tenant: &Uuid7,
        key_name: &str,
        edit: impl FnOnce(&SecretBytes) -> core::result::Result<Option<SecretBody>, E>,
    ) -> Result<core::result::Result<Rewritten, E>> {
        let mut connection = self.directory.database.acquire().await?;
        let mut transaction = connection.begin().await.map_err(query(CONTEXT_REWRITE))?;
        let row = sqlx::query_as::<_, TenantEnvelopeRow>(LOCK_TENANT_SECRET_ENVELOPE)
            .bind(tenant)
            .bind(key_name)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(query(CONTEXT_REWRITE))?;
        let Some(row) = row else {
            return Ok(Ok(Rewritten::Absent));
        };
        let Some(stored_kind) = Kind::parse(&row.meta_kind) else {
            return Err(ErrorKind::Unplaceable.into());
        };
        let envelope = row.envelope.into_envelope()?;
        let aad = Aad::tenant_secret(tenant.as_str(), key_name, envelope.kek_version());
        let current = envelope.open(&self.kek, &aad)?;
        let replacement = match edit(&current) {
            Ok(Some(replacement)) => replacement,
            Ok(None) => return Ok(Ok(Rewritten::Kept)),
            Err(refused) => return Ok(Err(refused)),
        };
        if replacement.kind() != stored_kind {
            return Err(ErrorKind::KindMismatch.into());
        }
        let sealed = self.sealer.seal(
            &self.kek,
            &Aad::tenant_secret_current(tenant.as_str(), key_name),
            replacement.plaintext(),
        )?;
        let result = sqlx::query(UPDATE_TENANT_SECRET)
            .bind(tenant)
            .bind(key_name)
            .bind(sealed.wrapped_dek())
            .bind(sealed.dek_nonce().as_slice())
            .bind(sealed.dek_tag().as_slice())
            .bind(sealed.payload_nonce().as_slice())
            .bind(sealed.payload_ciphertext())
            .bind(sealed.payload_tag().as_slice())
            .bind(sealed.kek_version())
            .bind(stored_kind.as_str())
            .execute(&mut *transaction)
            .await
            .map_err(query(CONTEXT_REWRITE))?;
        if result.rows_affected() != 1 {
            return Err(ErrorKind::KindMismatch.into());
        }
        transaction.commit().await.map_err(query(CONTEXT_REWRITE))?;
        Ok(Ok(Rewritten::Replaced))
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
