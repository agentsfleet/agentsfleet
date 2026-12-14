//! Opening one stored secret, for the daemon's own use.
//!
//! # This is not the tenant surface, and the distinction is the whole design
//!
//! The four workspace verbs — create, list, replace, delete — still return no
//! stored value to anybody, and [`crate::Directory`] still cannot decrypt. What
//! lands here is different in kind: an ingress path that has to CHECK a
//! signature needs the shared secret to compute a tag with, and no amount of
//! projection metadata substitutes for the bytes. The signed delivery never
//! sees them, and neither does any response body.
//!
//! So the rule is not "the vault never opens an envelope". It is:
//!
//! - No ROUTE returns a stored secret. Still true — nothing here is reachable
//!   from a handler that serializes what it gets back.
//! - The LIST performs zero decrypts. Still true, and still proved twice: by
//!   `Directory` holding no key and by the projection statement carrying no
//!   ciphertext column.
//! - Opening an envelope is [`Vault`]'s alone, because [`Vault`] is the half
//!   that holds the key. This module is on that half deliberately, so the
//!   read-and-delete half's inability to decrypt stays a property of its type.

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::secret::SecretBytes;

use crate::error::{Result, query};
use crate::secret::SecretName;
use crate::{Vault, sql};

/// The context a failed load reports under.
const CONTEXT_LOAD: &str = "open a stored secret";

impl Vault {
    /// The plaintext of one secret this workspace holds.
    ///
    /// `Ok(None)` for a name the workspace does not hold — indistinguishable
    /// from one that never existed, because the statement is scoped to the
    /// workspace and another tenant's name resolves no row rather than the
    /// wrong row.
    ///
    /// The bytes come back as [`SecretBytes`], which zeroes on drop. A caller
    /// that copies them into a `String` has left that guarantee behind and owns
    /// what happens next.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, a row whose envelope columns
    /// are not the widths this build reads, and an envelope that would not
    /// open. The last is deliberately one error however it failed — see
    /// `af_crypto::error` on why the two AEAD layers are indistinguishable.
    pub async fn load(&self, workspace: &Uuid7, name: &SecretName) -> Result<Option<SecretBytes>> {
        let mut connection = self.directory.database.acquire().await?;
        self.load_on(connection.as_mut(), workspace, name).await
    }

    /// As [`Self::load`], on a connection the caller already holds, so the
    /// read happens inside the caller's transaction and under its locks.
    ///
    /// # Errors
    /// As [`Self::load`].
    pub async fn load_on(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        name: &SecretName,
    ) -> Result<Option<SecretBytes>> {
        let row = sqlx::query_as::<_, crate::StoredEnvelope>(sql::SELECT_SECRET_ENVELOPE)
            .bind(workspace)
            .bind(name.as_str())
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;

        let Some(row) = row else {
            return Ok(None);
        };

        let envelope = row.into_envelope()?;

        // The same associated data the seal bound, so a ciphertext moved to
        // another workspace or another name does not open. That binding is the
        // reason the row's own identity is an input rather than a comment.
        let opened = envelope.open(&self.kek, &Aad::new(workspace.as_str(), name.as_str()))?;

        // No secret material in the line, and no length either: a length is a
        // narrowing fact about a key.
        let workspace_id = workspace.as_str();
        let secret_name = name.as_str();
        {
            let (workspace, name, event) = (&workspace_id, &secret_name, &"secret_opened");
            tracing::debug!(workspace, name, event);
        };
        Ok(Some(opened))
    }

    /// As [`Self::load`] for a name that came from data rather than a constant.
    ///
    /// A name the vault would refuse — empty, or past its bound — holds no row,
    /// so it answers `None` rather than raising: it came from a stored document
    /// or a fleet's declaration, so it is a misconfiguration to fail closed on,
    /// not an incident to wake an operator with.
    ///
    /// # Errors
    /// As [`Self::load`].
    pub async fn find(&self, workspace: &Uuid7, name: &str) -> Result<Option<SecretBytes>> {
        let Ok(name) = SecretName::parse(name) else {
            return Ok(None);
        };
        self.load(workspace, &name).await
    }

    /// As [`Self::find`], on a connection the caller already holds.
    ///
    /// # Errors
    /// As [`Self::load`].
    pub async fn find_on(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        name: &str,
    ) -> Result<Option<SecretBytes>> {
        let Ok(name) = SecretName::parse(name) else {
            return Ok(None);
        };
        self.load_on(connection, workspace, &name).await
    }

    /// Opens an envelope the caller read itself, under the workspace and name
    /// it is bound to.
    ///
    /// For the one reader whose own statement takes the row lock first
    /// (provider activation), so the key stays here and the caller never holds
    /// it.
    ///
    /// # Errors
    /// A row whose envelope columns are not the widths this build reads, and an
    /// envelope that would not open.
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

    /// Opens the requested names in one workspace-scoped read.
    ///
    /// Callers pass validated internal names; unrelated secrets are not selected.
    /// Plaintext remains zeroed on drop and must never be returned by a route.
    ///
    /// # Errors
    /// Reports storage failures, malformed envelopes or a failed open.
    pub async fn load_many(
        &self,
        workspace: &Uuid7,
        names: &[SecretName],
    ) -> Result<std::collections::BTreeMap<String, SecretBytes>> {
        if names.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        let mut connection = self.directory.database.acquire().await?;
        self.load_many_on(&mut connection, workspace, names).await
    }

    /// Opens the requested names on a caller-held connection (`CNX`).
    ///
    /// # Errors
    /// Reports storage failures, malformed envelopes or a failed open.
    pub async fn load_many_on(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        names: &[SecretName],
    ) -> Result<std::collections::BTreeMap<String, SecretBytes>> {
        if names.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        let selected: Vec<&str> = names.iter().map(SecretName::as_str).collect();
        let rows = sqlx::query_as::<_, NamedEnvelope>(sql::SELECT_NAMED_ENVELOPES)
            .bind(workspace)
            .bind(&selected)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        rows.into_iter()
            .map(|row| {
                let envelope = row.envelope.into_envelope()?;
                let opened =
                    envelope.open(&self.kek, &Aad::new(workspace.as_str(), &row.key_name))?;
                Ok((row.key_name, opened))
            })
            .collect()
    }
}

/// The name binds each returned envelope to its own associated data.
#[derive(sqlx::FromRow)]
struct NamedEnvelope {
    key_name: String,
    #[sqlx(flatten)]
    envelope: crate::StoredEnvelope,
}
