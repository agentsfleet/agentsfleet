//! The descriptors for a named set of credentials, in one keyless statement.

use std::collections::HashMap;

use af_core::id::Uuid7;
use af_secrets::Shape;

use crate::classified::Classified;
use crate::error::{Result, query};
use crate::projection::Kind;
use crate::{Directory, sql};

const CONTEXT_DESCRIBE: &str = "describe named secrets";

/// What one credential is, for a caller that already knows its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descriptor {
    /// What the credential is, as stated by its writer.
    pub classified: Classified,
    /// Whether a non-empty `api_key` is stored. Never the key.
    pub has_key: bool,
}

impl Descriptor {
    /// The known kind of this row, or `None` if unplaceable.
    #[must_use]
    pub const fn kind(&self) -> Option<Kind> {
        self.classified.kind()
    }

    /// The wire `kind` string.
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
}

impl Directory {
    /// Describes explicit workspace/name pairs in one metadata-only read.
    ///
    /// # Errors
    /// Reports an unavailable datastore or an unreadable stored projection.
    pub async fn describe_scoped(
        &self,
        references: &[(Uuid7, Box<str>)],
    ) -> Result<HashMap<(Uuid7, Box<str>), Descriptor>> {
        if references.is_empty() {
            return Ok(HashMap::new());
        }
        let (workspaces, names): (Vec<_>, Vec<_>) = references
            .iter()
            .map(|(workspace, name)| (workspace.clone(), name.as_ref()))
            .unzip();
        let mut connection = self.database.acquire().await?;
        let rows = sqlx::query_as::<_, ScopedDescriptorRow>(sql::SELECT_SCOPED_SECRET_DESCRIPTORS)
            .bind(&workspaces)
            .bind(&names)
            .fetch_all(connection.as_mut())
            .await
            .map_err(query(CONTEXT_DESCRIBE))?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let (name, descriptor) = row.descriptor.into_entry();
                ((row.workspace_id, name), descriptor)
            })
            .collect())
    }

    /// Describes each of `names` this workspace holds, by name.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn describe(
        &self,
        workspace: &Uuid7,
        names: &[&str],
    ) -> Result<HashMap<Box<str>, Descriptor>> {
        if names.is_empty() {
            return Ok(HashMap::new());
        }
        let mut connection = self.database.acquire().await?;
        self.describe_on(connection.as_mut(), workspace, names)
            .await
    }

    /// As [`Self::describe`], on a caller-held connection.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn describe_on(
        &self,
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        names: &[&str],
    ) -> Result<HashMap<Box<str>, Descriptor>> {
        if names.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query_as::<_, DescriptorRow>(sql::SELECT_SECRET_DESCRIPTORS)
            .bind(workspace)
            .bind(names)
            .fetch_all(connection)
            .await
            .map_err(query(CONTEXT_DESCRIBE))?;

        Ok(rows.into_iter().map(DescriptorRow::into_entry).collect())
    }
}

#[derive(Debug, sqlx::FromRow)]
struct DescriptorRow {
    key_name: String,
    meta_kind: String,
    meta_provider: Option<String>,
    meta_base_url: Option<String>,
    meta_has_key: Option<bool>,
    meta_host: Option<String>,
    meta_shape: Option<String>,
}

#[derive(Debug, sqlx::FromRow)]
struct ScopedDescriptorRow {
    workspace_id: Uuid7,
    #[sqlx(flatten)]
    descriptor: DescriptorRow,
}

impl DescriptorRow {
    fn into_entry(self) -> (Box<str>, Descriptor) {
        let descriptor = Descriptor {
            classified: Classified::classify(
                Some(self.meta_kind.as_str()),
                &self.key_name,
                self.meta_provider,
                self.meta_base_url,
                self.meta_host,
                self.meta_shape.as_deref(),
            ),
            has_key: self.meta_has_key.unwrap_or_default(),
        };
        (self.key_name.into_boxed_str(), descriptor)
    }
}
