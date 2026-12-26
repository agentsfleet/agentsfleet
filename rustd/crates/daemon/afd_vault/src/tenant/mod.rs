//! Organization-scoped secrets in `vault.tenant_secrets` (writes, deletes, rewrites).
//!
//! Stores connected-app OAuth credentials (`Kind::Connection`), org webhook
//! secrets (`Kind::WebhookSecret`), and custom remote MCP server inline tokens
//! (`Kind::McpToken`).
//!
//! Every row seals under [`Aad::tenant_secret`] (`\0agentsfleet.tenant-secret.v1\0`),
//! cryptographically separate from workspace rows in `vault.secrets`.

mod read;

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::secret::SecretBytes;
use jiff::Timestamp;
use sqlx::{Acquire as _, Transaction};

use crate::error::{ErrorKind, Result, query};
use crate::locked::Rewritten;
use crate::projection::Kind;
use crate::secret::SecretBody;
use crate::{StoredEnvelope, Vault};

const UPSERT_TENANT_SECRET: &str = include_str!("sql/upsert_tenant_secret.sql");
const DELETE_TENANT_SECRET: &str = include_str!("sql/delete_tenant_secret.sql");
const LOCK_TENANT_SECRET_ENVELOPE: &str = include_str!("sql/lock_tenant_secret_envelope.sql");
const UPDATE_TENANT_SECRET: &str = include_str!("sql/update_tenant_secret.sql");

const CONTEXT_UPSERT: &str = "upsert an organization secret";
const CONTEXT_DELETE: &str = "delete an organization secret";
const CONTEXT_REWRITE: &str = "rewrite an organization secret";

/// Prefix for custom MCP server inline token keys in `vault.tenant_secrets`.
pub const MCP_TOKEN_KEY_PREFIX: &str = "mcp:";

/// Builds the internal `vault.tenant_secrets.key_name` for a custom MCP server.
#[must_use]
pub fn mcp_token_key(server_id: &Uuid7) -> String {
    format!("{MCP_TOKEN_KEY_PREFIX}{}", server_id.as_str())
}

#[derive(sqlx::FromRow)]
pub(super) struct TenantEnvelopeRow {
    pub(super) meta_kind: String,
    #[sqlx(flatten)]
    pub(super) envelope: StoredEnvelope,
}

#[derive(sqlx::FromRow)]
pub(super) struct TenantNamedRow {
    pub(super) key_name: String,
    pub(super) meta_kind: String,
    #[sqlx(flatten)]
    pub(super) envelope: StoredEnvelope,
}

#[derive(sqlx::FromRow)]
pub(super) struct TenantSharedRow {
    pub(super) key_name: String,
    pub(super) meta_kind: String,
    #[sqlx(flatten)]
    pub(super) envelope: StoredEnvelope,
    pub(super) resolution_version: String,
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
}
