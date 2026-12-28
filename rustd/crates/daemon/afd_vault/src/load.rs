//! Opening stored secrets for the daemon's own use, failing closed on any
//! row whose `meta_kind` this daemon does not recognize.

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::secret::SecretBytes;

use crate::error::{Result, query};
use crate::projection::Kind;
use crate::secret::SecretName;
use crate::{Vault, sql};

const CONTEXT_LOAD: &str = "open a stored secret";

/// One opened secret paired with its validated stored [`Kind`].
#[derive(Debug)]
pub struct OpenedSecret {
    /// The row's stored kind, parsed before opening the envelope.
    pub kind: Kind,
    /// The decrypted plaintext bytes, wiped on drop.
    pub bytes: SecretBytes,
}

impl Vault {
    /// The plaintext and stored [`Kind`] of one secret this workspace holds.
    ///
    /// Returns `Ok(None)` if absent or if its `meta_kind` is unrecognized
    /// (failing closed before attempting decryption).
    ///
    /// # Errors
    /// Reports datastore, malformed-envelope, or AEAD failures.
    pub async fn load_with_kind(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
    ) -> Result<Option<OpenedSecret>> {
        let mut connection = self.directory.database.acquire().await?;
        self.load_on_with_kind(connection.as_mut(), workspace, name)
            .await
    }

    /// As [`Self::load_with_kind`], on a caller-held connection.
    ///
    /// # Errors
    /// As [`Self::load_with_kind`].
    pub async fn load_on_with_kind(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        name: &SecretName,
    ) -> Result<Option<OpenedSecret>> {
        let row = sqlx::query_as::<_, KindEnvelope>(sql::SELECT_SECRET_ENVELOPE)
            .bind(workspace)
            .bind(name.as_str())
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;

        let Some(row) = row else {
            return Ok(None);
        };
        self.open_checked(row.envelope, workspace, name, &row.meta_kind, |_| true)
    }

    /// The plaintext of one secret this workspace holds.
    ///
    /// # Errors
    /// As [`Self::load_with_kind`].
    pub async fn load(&self, workspace: &Uuid7, name: &SecretName) -> Result<Option<SecretBytes>> {
        Ok(self
            .load_with_kind(workspace, name)
            .await?
            .map(|opened| opened.bytes))
    }

    /// As [`Self::load_with_kind`] for a name from data rather than a constant.
    ///
    /// # Errors
    /// As [`Self::load_with_kind`].
    pub async fn find_with_kind(
        &self,
        workspace: &Uuid7,
        name: &str,
    ) -> Result<Option<OpenedSecret>> {
        let Ok(name) = SecretName::parse(name) else {
            return Ok(None);
        };
        self.load_with_kind(workspace, &name).await
    }

    /// As [`Self::find_with_kind`], on a caller-held connection.
    ///
    /// # Errors
    /// As [`Self::load_with_kind`].
    pub async fn find_on_with_kind(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        name: &str,
    ) -> Result<Option<OpenedSecret>> {
        let Ok(name) = SecretName::parse(name) else {
            return Ok(None);
        };
        self.load_on_with_kind(connection, workspace, &name).await
    }

    /// As [`Self::load`] for a name from data rather than a constant.
    ///
    /// # Errors
    /// As [`Self::load`].
    pub async fn find(&self, workspace: &Uuid7, name: &str) -> Result<Option<SecretBytes>> {
        Ok(self
            .find_with_kind(workspace, name)
            .await?
            .map(|opened| opened.bytes))
    }

    /// Opens an envelope the caller read itself, under the workspace and name
    /// it is bound to.
    ///
    /// # Errors
    /// Reports malformed-envelope or AEAD failures.
    pub fn open_stored(
        &self,
        stored: crate::StoredEnvelope,
        workspace: &Uuid7,
        name: &str,
    ) -> Result<SecretBytes> {
        Ok(stored
            .into_envelope()?
            .open(&self.kek, &Aad::new(workspace.as_str(), name))?)
    }

    /// Opens an envelope the caller read itself when `name` is a valid
    /// [`SecretName`], `meta_kind` is a recognized [`Kind`], and `allow`
    /// accepts that kind.
    ///
    /// Fails closed before attempting decryption: an invalid name, an
    /// unrecognized `meta_kind` (logged as `secret_unplaceable_refused`), or a
    /// disallowed kind returns `Ok(None)` without opening the envelope.
    ///
    /// # Errors
    /// Reports malformed-envelope or AEAD failures when the kind is accepted.
    pub fn open_stored_if_kind(
        &self,
        stored: crate::StoredEnvelope,
        workspace: &Uuid7,
        name: &str,
        meta_kind: &str,
        allow: impl FnOnce(Kind) -> bool,
    ) -> Result<Option<OpenedSecret>> {
        let Ok(name) = SecretName::parse(name) else {
            return Ok(None);
        };
        self.open_checked(stored, workspace, &name, meta_kind, allow)
    }

    fn open_checked(
        &self,
        stored: crate::StoredEnvelope,
        workspace: &Uuid7,
        name: &SecretName,
        meta_kind: &str,
        allow: impl FnOnce(Kind) -> bool,
    ) -> Result<Option<OpenedSecret>> {
        let Some(kind) = Kind::parse(meta_kind) else {
            let (error_code, name, stored, event) = (
                af_core::error_code::VAULT_DATA_INVALID.as_str(),
                name.as_str(),
                meta_kind,
                "secret_unplaceable_refused",
            );
            tracing::warn!(error_code, name, stored, event);
            return Ok(None);
        };
        if !allow(kind) {
            return Ok(None);
        }
        let bytes = self.open_stored(stored, workspace, name.as_str())?;
        let opened = OpenedSecret { kind, bytes };
        let (workspace, name, kind, event) = (
            workspace.as_str(),
            name.as_str(),
            opened.kind.as_str(),
            "secret_opened",
        );
        tracing::debug!(workspace, name, kind, event);
        Ok(Some(opened))
    }

    /// Opens the requested names in one workspace-scoped read, returning each
    /// row's [`Kind`] alongside its plaintext and skipping unplaceable rows.
    ///
    /// # Errors
    /// Reports storage failures, malformed envelopes, or failed opens.
    pub async fn load_many_with_kind(
        &self,
        workspace: &Uuid7,
        names: &[SecretName],
    ) -> Result<BTreeMap<String, OpenedSecret>> {
        if names.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut connection = self.directory.database.acquire().await?;
        self.load_many_on_with_kind(&mut connection, workspace, names)
            .await
    }

    /// As [`Self::load_many_with_kind`], on a caller-held connection.
    ///
    /// # Errors
    /// Reports storage failures, malformed envelopes, or failed opens.
    pub async fn load_many_on_with_kind(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        names: &[SecretName],
    ) -> Result<BTreeMap<String, OpenedSecret>> {
        if names.is_empty() {
            return Ok(BTreeMap::new());
        }
        let selected: Vec<&str> = names.iter().map(SecretName::as_str).collect();
        let rows = sqlx::query_as::<_, NamedEnvelope>(sql::SELECT_NAMED_ENVELOPES)
            .bind(workspace)
            .bind(&selected)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        let mut out = BTreeMap::new();
        for row in rows {
            let Some(kind) = Kind::parse(&row.meta_kind) else {
                let (error_code, name, stored, event) = (
                    af_core::error_code::VAULT_DATA_INVALID.as_str(),
                    row.key_name.as_str(),
                    row.meta_kind.as_str(),
                    "secret_unplaceable_refused",
                );
                tracing::warn!(error_code, name, stored, event);
                continue;
            };
            let envelope = row.envelope.into_envelope()?;
            let bytes = envelope.open(&self.kek, &Aad::new(workspace.as_str(), &row.key_name))?;
            out.insert(row.key_name, OpenedSecret { kind, bytes });
        }
        Ok(out)
    }

    /// Opens the requested names in one workspace-scoped read.
    ///
    /// # Errors
    /// Reports storage failures, malformed envelopes, or failed opens.
    pub async fn load_many(
        &self,
        workspace: &Uuid7,
        names: &[SecretName],
    ) -> Result<BTreeMap<String, SecretBytes>> {
        Ok(self
            .load_many_with_kind(workspace, names)
            .await?
            .into_iter()
            .map(|(name, opened)| (name, opened.bytes))
            .collect())
    }
}

#[derive(sqlx::FromRow)]
struct KindEnvelope {
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: crate::StoredEnvelope,
}

#[derive(sqlx::FromRow)]
struct NamedEnvelope {
    key_name: String,
    meta_kind: String,
    #[sqlx(flatten)]
    envelope: crate::StoredEnvelope,
}
