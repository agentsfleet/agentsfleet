//! Provider-agnostic checkout repository configuration (`fleet.repositories`).

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;
use sqlx::Acquire as _;

use crate::repository_sql;
use crate::{Result, error};

const CONTEXT_LIST: &str = "fleet_repository.list";
const CONTEXT_ADD: &str = "fleet_repository.add";
const CONTEXT_REMOVE: &str = "fleet_repository.remove";

/// One checkout repository configured on a fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryRow {
    /// Row identifier.
    pub id: String,
    /// Git provider (`github`, `gitlab`, ...).
    pub provider: String,
    /// Qualified repository path (`owner/name` or `group/subgroup/name`).
    pub repository: String,
    /// Optional base branch checked out on startup.
    pub base_branch: Option<String>,
    /// When the row was added.
    pub created_at: Timestamp,
}

/// Outcome of adding/replacing a checkout repository on a fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddRepositoryOutcome {
    /// Configured on the fleet.
    Added(RepositoryRow),
    /// The workspace holds no fleet with that id.
    FleetAbsent,
}

/// Outcome of removing a configured checkout repository from a fleet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveRepositoryOutcome {
    /// Removed cleanly.
    Removed,
    /// No such repository row on that fleet.
    RepositoryAbsent,
    /// The workspace holds no fleet with that id.
    FleetAbsent,
}

/// Store for `fleet.repositories`.
#[derive(Debug, Clone)]
pub struct FleetRepositories {
    database: Db,
    entropy: Entropy,
}

impl FleetRepositories {
    /// Creates a repository-config store over `database`.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self { database, entropy }
    }

    /// Lists configured checkout repositories for `fleet`, oldest first.
    /// Returns `Ok(None)` when `workspace` holds no fleet with that id.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn list(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> Result<Option<Vec<RepositoryRow>>> {
        let mut connection = self.database.acquire().await?;
        let rows = sqlx::query_as::<_, StoredRepository>(repository_sql::SELECT_FLEET_REPOSITORIES)
            .bind(fleet)
            .bind(workspace)
            .fetch_all(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_LIST))?;
        if rows.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            rows.into_iter()
                .filter_map(StoredRepository::into_row)
                .collect(),
        ))
    }

    /// Attaches (or replaces `base_branch` for) `(provider, repository)` on `fleet`.
    ///
    /// # Errors
    /// Reports a datastore or entropy failure.
    pub async fn add(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        provider: &str,
        repository: &str,
        base_branch: Option<&str>,
        now: Timestamp,
    ) -> Result<AddRepositoryOutcome> {
        let id = self.entropy.uuid7(now)?;
        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(error::query(CONTEXT_ADD))?;
        let fleet_exists: bool = sqlx::query_scalar(crate::sql::LOCK_FLEET_THREAD)
            .bind(fleet)
            .bind(workspace)
            .fetch_one(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_ADD))?;
        if !fleet_exists {
            return Ok(AddRepositoryOutcome::FleetAbsent);
        }
        sqlx::query(repository_sql::DELETE_REPOSITORY_BY_NAME)
            .bind(fleet)
            .bind(provider)
            .bind(repository)
            .execute(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_ADD))?;
        let inserted = sqlx::query_as::<_, InsertedRepository>(repository_sql::INSERT_REPOSITORY)
            .bind(&id)
            .bind(fleet)
            .bind(workspace)
            .bind(provider)
            .bind(repository)
            .bind(base_branch)
            .fetch_one(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_ADD))?;
        tx.commit().await.map_err(error::query(CONTEXT_ADD))?;
        if !inserted.fleet_exists {
            return Ok(AddRepositoryOutcome::FleetAbsent);
        }
        Ok(inserted.into_row().map_or(
            AddRepositoryOutcome::FleetAbsent,
            AddRepositoryOutcome::Added,
        ))
    }

    /// Removes one repository row by `repository_id`.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn remove(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        repository_id: &Uuid7,
    ) -> Result<RemoveRepositoryOutcome> {
        let mut connection = self.database.acquire().await?;
        let (fleet_exists, removed): (bool, bool) =
            sqlx::query_as(repository_sql::DELETE_REPOSITORY)
                .bind(repository_id)
                .bind(fleet)
                .bind(workspace)
                .fetch_one(&mut *connection)
                .await
                .map_err(error::query(CONTEXT_REMOVE))?;
        Ok(match (fleet_exists, removed) {
            (false, _) => RemoveRepositoryOutcome::FleetAbsent,
            (true, true) => RemoveRepositoryOutcome::Removed,
            (true, false) => RemoveRepositoryOutcome::RepositoryAbsent,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct StoredRepository {
    id: Option<Uuid7>,
    provider: Option<String>,
    repository: Option<String>,
    base_branch: Option<String>,
    created_at: Option<jiff_sqlx::Timestamp>,
}

impl StoredRepository {
    fn into_row(self) -> Option<RepositoryRow> {
        Some(RepositoryRow {
            id: self.id?.into(),
            provider: self.provider?,
            repository: self.repository?,
            base_branch: self.base_branch,
            created_at: self.created_at?.to_jiff(),
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct InsertedRepository {
    fleet_exists: bool,
    id: Option<Uuid7>,
    provider: Option<String>,
    repository: Option<String>,
    base_branch: Option<String>,
    created_at: Option<jiff_sqlx::Timestamp>,
}

impl InsertedRepository {
    fn into_row(self) -> Option<RepositoryRow> {
        Some(RepositoryRow {
            id: self.id?.into(),
            provider: self.provider?,
            repository: self.repository?,
            base_branch: self.base_branch,
            created_at: self.created_at?.to_jiff(),
        })
    }
}
