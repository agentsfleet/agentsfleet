//! Locked vault reads (`FOR SHARE`) and compare-and-swap rewrites (`FOR UPDATE`).

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::secret::SecretBytes;
use sqlx::{Acquire as _, PgConnection};

use crate::error::{ErrorKind, Result, query};
use crate::projection::Kind;
use crate::secret::{SecretBody, SecretName};
use crate::write::update_row;
use crate::{StoredEnvelope, Vault, sql};

const CONTEXT_SHARED: &str = "opening declared secrets under a share lock";
const CONTEXT_REWRITE: &str = "rewriting one secret under its row lock";

/// One opened secret paired with its validated [`Kind`] and generation digest.
#[derive(Debug)]
pub struct Generation {
    /// The row's name.
    pub name: String,
    /// The row's stored kind.
    pub kind: Kind,
    /// What it holds, zeroed on drop.
    pub plaintext: SecretBytes,
    /// A digest of the row's id, key version, and ciphertext.
    pub generation: String,
}

/// What one [`Vault::rewrite`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rewritten {
    /// The row now holds the edit's plaintext.
    Replaced,
    /// The edit chose to leave the row as it was.
    Kept,
    /// No such row: nothing was written, and nothing was created.
    Absent,
}

#[derive(sqlx::FromRow)]
struct SharedRow {
    key_name: String,
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: StoredEnvelope,
    resolution_version: String,
}

#[derive(sqlx::FromRow)]
struct LockedEnvelopeRow {
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: StoredEnvelope,
}

impl Vault {
    /// Opens `names` in `workspace` under a share lock on the caller's
    /// transaction, each with its kind and generation. Rows whose `meta_kind`
    /// is unrecognized are skipped without opening their envelopes.
    ///
    /// # Errors
    /// Reports SQL, malformed-envelope, or AEAD failures.
    pub async fn open_shared_on(
        &self,
        connection: &mut PgConnection,
        workspace: &Uuid7,
        names: &[String],
    ) -> Result<Vec<Generation>> {
        let rows = sqlx::query_as::<_, SharedRow>(sql::SELECT_SHARED_GENERATIONS)
            .bind(workspace)
            .bind(names)
            .fetch_all(connection)
            .await
            .map_err(query(CONTEXT_SHARED))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(kind) = Kind::parse(&row.meta_kind) else {
                let error_code = af_core::error_code::VAULT_DATA_INVALID.as_str();
                let secret_name = row.key_name.as_str();
                let stored = row.meta_kind.as_str();
                tracing::warn!(
                    error_code,
                    name = secret_name,
                    stored,
                    event = "secret_unplaceable_refused"
                );
                continue;
            };
            let plaintext = row
                .envelope
                .into_envelope()?
                .open(&self.kek, &Aad::new(workspace.as_str(), &row.key_name))?;
            out.push(Generation {
                name: row.key_name,
                kind,
                plaintext,
                generation: row.resolution_version,
            });
        }
        Ok(out)
    }

    /// Rewrites one secret in place inside one transaction holding its row lock
    /// across the read, edit, and write.
    ///
    /// Requires the replacement body's [`Kind`] to match the locked row's
    /// `meta_kind`, and requires the `UPDATE` to affect exactly one row so a
    /// kind mismatch never silently reports [`Rewritten::Replaced`].
    ///
    /// # Errors
    /// Reports datastore, envelope, unplaceable-kind, or kind-mismatch errors.
    /// `edit`'s own refusal comes back as the inner `Err`.
    pub async fn rewrite<E>(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        edit: impl FnOnce(&SecretBytes) -> core::result::Result<Option<SecretBody>, E>,
    ) -> Result<core::result::Result<Rewritten, E>> {
        let mut connection = self.directory.database.acquire().await?;
        let mut transaction = connection.begin().await.map_err(query(CONTEXT_REWRITE))?;
        let row = sqlx::query_as::<_, LockedEnvelopeRow>(sql::LOCK_SECRET_ENVELOPE)
            .bind(workspace)
            .bind(name.as_str())
            .fetch_optional(&mut *transaction)
            .await
            .map_err(query(CONTEXT_REWRITE))?;
        let Some(row) = row else {
            return Ok(Ok(Rewritten::Absent));
        };
        let Some(stored_kind) = Kind::parse(&row.meta_kind) else {
            let error_code = af_core::error_code::VAULT_DATA_INVALID.as_str();
            let secret_name = name.as_str();
            let stored = row.meta_kind.as_str();
            tracing::warn!(
                error_code,
                name = secret_name,
                stored,
                event = "secret_unplaceable_refused"
            );
            return Err(ErrorKind::Unplaceable.into());
        };
        let aad = Aad::new(workspace.as_str(), name.as_str());
        let current = row.envelope.into_envelope()?.open(&self.kek, &aad)?;
        let replacement = match edit(&current) {
            Ok(Some(replacement)) => replacement,
            Ok(None) => return Ok(Ok(Rewritten::Kept)),
            Err(refused) => return Ok(Err(refused)),
        };
        if replacement.kind() != stored_kind {
            return Err(ErrorKind::KindMismatch.into());
        }
        let sealed = self.seal(workspace, name, &replacement)?;
        let rows = update_row(
            &mut transaction,
            workspace,
            name,
            &sealed,
            replacement.projection(),
            CONTEXT_REWRITE,
        )
        .await?;
        if rows != 1 {
            return Err(ErrorKind::KindMismatch.into());
        }
        transaction.commit().await.map_err(query(CONTEXT_REWRITE))?;
        Ok(Ok(Rewritten::Replaced))
    }
}
