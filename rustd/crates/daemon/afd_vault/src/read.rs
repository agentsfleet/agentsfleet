//! The list and keyless host lookups, served from projection columns alone.
//!
//! One statement, one round trip, no key unwrap and no AES-GCM open.
//! [`Directory`] holds no key, so it cannot decrypt even if a statement returned
//! ciphertext.

use af_core::id::Uuid7;
use af_secrets::Shape;

use crate::classified::Classified;
use crate::error::{Result, query};
use crate::projection::Kind;
use crate::{Directory, sql};

const CONTEXT_LIST: &str = "list workspace secrets";
const CONTEXT_HOST_HOLDER: &str = "look up secret holding a host";

/// One credential as the list shows it — every field non-secret by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretSummary {
    /// The name the secret is stored under.
    pub name: String,
    /// When it was first stored.
    pub created_at: jiff::Timestamp,
    /// What it is, as the writer stated and the server projected.
    pub classified: Classified,
}

impl SecretSummary {
    /// The known kind of this row, or `None` if unplaceable.
    #[must_use]
    pub const fn kind(&self) -> Option<Kind> {
        self.classified.kind()
    }

    /// The wire `kind` string for the list API.
    #[must_use]
    pub const fn wire_kind(&self) -> &'static str {
        self.classified.wire_kind()
    }

    /// The provider label, for the kinds that carry one.
    #[must_use]
    pub fn provider(&self) -> Option<&str> {
        self.classified.provider()
    }

    /// The custom endpoint URL, where one may be displayed.
    #[must_use]
    pub fn base_url(&self) -> Option<&str> {
        self.classified.base_url()
    }

    /// The canonical host this `custom_secret` signs in to, if any.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        self.classified.host()
    }

    /// The sign-in shape of this `custom_secret`, if known.
    #[must_use]
    pub const fn shape(&self) -> Option<Shape> {
        self.classified.shape()
    }

    /// The wire spelling of [`Self::shape`], if known.
    #[must_use]
    pub const fn shape_str(&self) -> Option<&'static str> {
        match self.classified.shape() {
            Some(shape) => Some(shape.as_str()),
            None => None,
        }
    }
}

impl Directory {
    /// Every secret `workspace` holds, by name, ordered ascending.
    ///
    /// # Errors
    /// Reports a datastore failure or decode mismatch. Unrecognized kinds do
    /// not fail the list: they classify as [`Classified::Unplaceable`].
    pub async fn list(&self, workspace: &Uuid7) -> Result<Vec<SecretSummary>> {
        let mut connection = self.database.acquire().await?;
        let rows = sqlx::query_as::<_, ProjectionRow>(sql::SELECT_SECRET_PROJECTIONS)
            .bind(workspace)
            .fetch_all(connection.as_mut())
            .await
            .map_err(query(CONTEXT_LIST))?;

        Ok(rows.into_iter().map(SecretSummary::from).collect())
    }

    /// Finds the name of the `custom_secret` currently holding canonical `host`
    /// in `workspace`, without decrypting anything.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn find_host_holder(&self, workspace: &Uuid7, host: &str) -> Result<Option<String>> {
        let mut connection = self.database.acquire().await?;
        let row: Option<KeyNameRow> = sqlx::query_as(sql::SELECT_HOST_HOLDER)
            .bind(workspace)
            .bind(host)
            .fetch_optional(connection.as_mut())
            .await
            .map_err(query(CONTEXT_HOST_HOLDER))?;
        Ok(row.map(|row| row.key_name))
    }

    /// Finds any `(secret_name, host)` pairs in `workspace` holding any of the
    /// canonical `hosts`, without decrypting anything.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn find_host_holders(
        &self,
        workspace: &Uuid7,
        hosts: &[&str],
    ) -> Result<Vec<(String, String)>> {
        if hosts.is_empty() {
            return Ok(Vec::new());
        }
        let mut connection = self.database.acquire().await?;
        let rows: Vec<HostHolderRow> = sqlx::query_as(sql::SELECT_HOST_HOLDERS)
            .bind(workspace)
            .bind(hosts)
            .fetch_all(connection.as_mut())
            .await
            .map_err(query(CONTEXT_HOST_HOLDER))?;
        Ok(rows
            .into_iter()
            .map(|row| (row.key_name, row.meta_host))
            .collect())
    }
}

#[derive(Debug, sqlx::FromRow)]
struct KeyNameRow {
    key_name: String,
}

#[derive(Debug, sqlx::FromRow)]
struct HostHolderRow {
    key_name: String,
    meta_host: String,
}

#[derive(Debug, sqlx::FromRow)]
struct ProjectionRow {
    key_name: String,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    created_at: jiff::Timestamp,
    meta_kind: String,
    meta_provider: Option<String>,
    meta_base_url: Option<String>,
    meta_host: Option<String>,
    meta_shape: Option<String>,
}

impl From<ProjectionRow> for SecretSummary {
    fn from(row: ProjectionRow) -> Self {
        let classified = Classified::classify(
            Some(row.meta_kind.as_str()),
            &row.key_name,
            row.meta_provider,
            row.meta_base_url,
            row.meta_host,
            row.meta_shape.as_deref(),
        );
        Self {
            name: row.key_name,
            created_at: row.created_at,
            classified,
        }
    }
}
