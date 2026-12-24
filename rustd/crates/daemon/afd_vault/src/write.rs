//! The vault write verbs: claiming a name, replacing a body under its locked
//! kind, and locking a row's kind inside a transaction.

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::envelope::Envelope;
use afd_db::constraint::violates_unique;
use jiff::Timestamp;
use sqlx::Transaction;

use crate::error::{ErrorKind, Result, query};
use crate::projection::{Kind, Projection};
use crate::secret::{SecretBody, SecretName};
use crate::{Vault, sql};

const CONTEXT_CREATE: &str = "claim a secret name";
const CONTEXT_REPLACE: &str = "replace a secret body";
const CONTEXT_LOCK_KIND: &str = "lock secret kind for replace";

#[derive(sqlx::FromRow)]
struct MetaKindRow {
    meta_kind: String,
}

impl Vault {
    /// Begins a transaction on this vault's database pool.
    ///
    /// # Errors
    /// Reports datastore unavailability or transaction start failures.
    pub async fn begin(&self) -> Result<Transaction<'static, sqlx::Postgres>> {
        let connection = self.directory.database.acquire().await?;
        Transaction::begin(connection, None)
            .await
            .map_err(query(CONTEXT_CREATE))
    }

    /// Locks the row at `(workspace, name)` with `FOR UPDATE` and returns:
    /// - `Ok(None)` if no row exists;
    /// - `Ok(Some(None))` if the row's `meta_kind` is unrecognized (`Unplaceable`);
    /// - `Ok(Some(Some(kind)))` if the row exists with a known [`Kind`].
    ///
    /// # Errors
    /// Reports a datastore query failure.
    pub async fn lock_kind_in(
        &self,
        transaction: &mut Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        name: &SecretName,
    ) -> Result<Option<Option<Kind>>> {
        let row: Option<MetaKindRow> = sqlx::query_as(sql::LOCK_SECRET_KIND)
            .bind(workspace)
            .bind(name.as_str())
            .fetch_optional(&mut **transaction)
            .await
            .map_err(query(CONTEXT_LOCK_KIND))?;
        Ok(row.map(|row| Kind::parse(&row.meta_kind)))
    }

    /// Stores `body` under a name this workspace does not yet hold.
    ///
    /// # Errors
    /// Refuses a taken name (`NameTaken`), datastore errors, or sealing errors.
    pub async fn create(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        body: &SecretBody,
        now: Timestamp,
    ) -> Result<()> {
        let mut transaction = self.begin().await?;
        let fleets = self
            .create_in(&mut transaction, workspace, name, body, now)
            .await?;
        self.commit_activity(transaction, fleets)
            .await
            .map_err(query(CONTEXT_CREATE))?;
        Ok(())
    }

    /// [`Self::create`], inside a caller-owned transaction.
    ///
    /// # Errors
    /// As [`Self::create`].
    pub async fn create_in(
        &self,
        transaction: &mut Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        name: &SecretName,
        body: &SecretBody,
        now: Timestamp,
    ) -> Result<afd_turns::view::activity::Announcement> {
        let envelope = self.seal(workspace, name, body)?;
        let id = self.entropy.uuid7(now)?;
        let projection = body.projection();

        let written = sqlx::query(sql::INSERT_SECRET_IF_ABSENT)
            .bind(id)
            .bind(workspace)
            .bind(name.as_str())
            .bind(envelope.wrapped_dek())
            .bind(envelope.dek_nonce().as_slice())
            .bind(envelope.dek_tag().as_slice())
            .bind(envelope.payload_nonce().as_slice())
            .bind(envelope.payload_ciphertext())
            .bind(envelope.payload_tag().as_slice())
            .bind(envelope.kek_version())
            .bind(projection.kind.as_str())
            .bind(projection.provider.as_deref())
            .bind(projection.base_url.as_deref())
            .bind(projection.has_key)
            .bind(projection.host.as_deref())
            .bind(projection.shape.map(af_secrets::Shape::as_str))
            .execute(&mut **transaction)
            .await
            .map_err(|failure| {
                if violates_unique(&failure, "uq_secrets_hosted_provider_name") {
                    ErrorKind::NameReserved.into()
                } else {
                    query(CONTEXT_CREATE)(failure)
                }
            })?;

        if written.rows_affected() == 0 {
            return Err(ErrorKind::NameTaken.into());
        }
        let fleets =
            record_access_activity(transaction, workspace, name, projection, CONTEXT_CREATE)
                .await?;
        let (workspace, name, kind, event) = (
            workspace.as_str(),
            name.as_str(),
            projection.kind.as_str(),
            "secret_created",
        );
        tracing::debug!(workspace, name, kind, event);
        Ok(fleets)
    }

    /// Replaces the whole body of a secret this workspace already holds,
    /// locking the row first and passing its stored [`Kind`] to `prepare` so
    /// the caller can validate permissions and parse the body against the
    /// authoritative kind inside one transaction.
    ///
    /// # Errors
    /// Reports `NotFound`, `Unplaceable`, `KindMismatch`, or
    /// datastore/sealing errors. Caller validation failures return as `Ok(Err(e))`.
    pub async fn replace_locked<E>(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        prepare: impl FnOnce(Kind) -> core::result::Result<SecretBody, E>,
    ) -> Result<core::result::Result<(), E>> {
        let mut transaction = self.begin().await?;
        let locked = self.lock_kind_in(&mut transaction, workspace, name).await?;
        let stored_kind = match locked {
            None => return Err(ErrorKind::NotFound.into()),
            Some(None) => return Err(ErrorKind::Unplaceable.into()),
            Some(Some(kind)) => kind,
        };
        let body = match prepare(stored_kind) {
            Ok(body) => body,
            Err(refused) => return Ok(Err(refused)),
        };
        if body.kind() != stored_kind {
            return Err(ErrorKind::KindMismatch.into());
        }
        let envelope = self.seal(workspace, name, &body)?;
        let projection = body.projection();
        let rows = update_row(
            &mut transaction,
            workspace,
            name,
            &envelope,
            projection,
            CONTEXT_REPLACE,
        )
        .await?;
        if rows != 1 {
            return Err(ErrorKind::KindMismatch.into());
        }
        let fleets = record_access_activity(
            &mut transaction,
            workspace,
            name,
            projection,
            CONTEXT_REPLACE,
        )
        .await?;
        self.commit_activity(transaction, fleets)
            .await
            .map_err(query(CONTEXT_REPLACE))?;
        let (workspace, name, kind, event) = (
            workspace.as_str(),
            name.as_str(),
            projection.kind.as_str(),
            "secret_replaced",
        );
        tracing::debug!(workspace, name, kind, event);
        Ok(Ok(()))
    }

    /// Replaces the whole body of a secret this workspace already holds,
    /// requiring the row's stored `meta_kind` to match `body.kind()`.
    ///
    /// # Errors
    /// Refuses missing rows (`NotFound`), mismatched kind (`KindMismatch`),
    /// datastore errors, or sealing errors.
    pub async fn replace(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        body: &SecretBody,
    ) -> Result<()> {
        let mut transaction = self.begin().await?;
        let fleets = self
            .replace_in(&mut transaction, workspace, name, body)
            .await?;
        self.commit_activity(transaction, fleets)
            .await
            .map_err(query(CONTEXT_REPLACE))?;
        Ok(())
    }

    /// [`Self::replace`], inside a caller-owned transaction.
    ///
    /// Locks the row to distinguish "not found" from "kind differs", then
    /// updates with `WHERE ... AND meta_kind = $10` requiring one row affected.
    ///
    /// # Errors
    /// As [`Self::replace`].
    pub async fn replace_in(
        &self,
        transaction: &mut Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        name: &SecretName,
        body: &SecretBody,
    ) -> Result<afd_turns::view::activity::Announcement> {
        let locked = self.lock_kind_in(transaction, workspace, name).await?;
        match locked {
            None => return Err(ErrorKind::NotFound.into()),
            Some(None) => return Err(ErrorKind::Unplaceable.into()),
            Some(Some(existing)) if existing != body.kind() => {
                return Err(ErrorKind::KindMismatch.into());
            }
            Some(Some(_matching)) => {}
        }

        let envelope = self.seal(workspace, name, body)?;
        let projection = body.projection();

        let rows = update_row(
            transaction,
            workspace,
            name,
            &envelope,
            projection,
            CONTEXT_REPLACE,
        )
        .await?;

        if rows != 1 {
            return Err(ErrorKind::KindMismatch.into());
        }
        let fleets =
            record_access_activity(transaction, workspace, name, projection, CONTEXT_REPLACE)
                .await?;
        let (workspace, name, kind, event) = (
            workspace.as_str(),
            name.as_str(),
            projection.kind.as_str(),
            "secret_replaced",
        );
        tracing::debug!(workspace, name, kind, event);
        Ok(fleets)
    }

    /// Seals `body` for the row at `(workspace, name)`.
    pub(crate) fn seal(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        body: &SecretBody,
    ) -> Result<Envelope> {
        Ok(self.sealer.seal(
            &self.kek,
            &Aad::new(workspace.as_str(), name.as_str()),
            body.plaintext(),
        )?)
    }
}

/// Records an `access_saved` receipt for vault rows that fleets consume.
///
/// Connections and host-bound custom secrets notify unrestricted active fleets
/// plus trigger holders; webhook secrets and hostless custom secrets notify
/// trigger holders only; platform, model, and encryption keys write nothing.
async fn record_access_activity(
    transaction: &mut Transaction<'_, sqlx::Postgres>,
    workspace: &Uuid7,
    name: &SecretName,
    projection: &Projection,
    context: &'static str,
) -> Result<afd_turns::view::activity::Announcement> {
    let workspace_default = match projection.kind {
        Kind::Connection => true,
        Kind::CustomSecret => projection.host.is_some(),
        Kind::WebhookSecret => false,
        Kind::ProviderKey | Kind::CustomEndpoint | Kind::PlatformKey | Kind::EncryptionKey => {
            return Ok(afd_turns::view::activity::Announcement::default());
        }
    };
    afd_turns::view::activity::record_access_on(
        transaction,
        workspace,
        name.as_str(),
        workspace_default,
    )
    .await
    .map_err(query(context))
}

/// Writes `envelope` and the `projection` that describes it over the row at
/// `(workspace, name)` when `meta_kind` matches, returning affected row count.
pub(crate) async fn update_row(
    transaction: &mut Transaction<'_, sqlx::Postgres>,
    workspace: &Uuid7,
    name: &SecretName,
    envelope: &Envelope,
    projection: &Projection,
    context: &'static str,
) -> Result<u64> {
    let written = sqlx::query(sql::UPDATE_SECRET)
        .bind(workspace)
        .bind(name.as_str())
        .bind(envelope.wrapped_dek())
        .bind(envelope.dek_nonce().as_slice())
        .bind(envelope.dek_tag().as_slice())
        .bind(envelope.payload_nonce().as_slice())
        .bind(envelope.payload_ciphertext())
        .bind(envelope.payload_tag().as_slice())
        .bind(envelope.kek_version())
        .bind(projection.kind.as_str())
        .bind(projection.provider.as_deref())
        .bind(projection.base_url.as_deref())
        .bind(projection.has_key)
        .bind(projection.host.as_deref())
        .bind(projection.shape.map(af_secrets::Shape::as_str))
        .execute(&mut **transaction)
        .await
        .map_err(query(context))?;
    Ok(written.rows_affected())
}
