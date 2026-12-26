//! Provider-agnostic checkout repository configuration (`fleet.repositories`).

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;
use sqlx::{Acquire as _, PgConnection};

use crate::repository_sql;
use crate::{Result, error};

const CONTEXT_LIST: &str = "fleet_repository.list";
const CONTEXT_ADD: &str = "fleet_repository.add";
const CONTEXT_UPDATE: &str = "fleet_repository.update";
const CONTEXT_REMOVE: &str = "fleet_repository.remove";

const ACTIVE_STATUS: &str = "active";
/// Bounded by Postgres insert budget and Firecracker checkout disk/startup budgets.
const MAX_FLEET_REPOSITORIES: usize = 50;

/// Returns the final checkout directory name (`name` in `owner/name` or
/// `group/subgroup/name`) used when cloning a repository into the sandbox.
#[must_use]
pub fn repository_basename(repository: &str) -> &str {
    let trimmed = repository.trim();
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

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
    /// The fleet is archived and cannot be edited.
    FleetArchived,
    /// Another configured repository already uses the same checkout folder basename.
    BasenameConflict,
    /// The fleet already holds the maximum number of checkout repositories.
    LimitReached,
}

/// Outcome of updating a configured checkout repository's base branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateRepositoryOutcome {
    /// Updated in place.
    Updated(RepositoryRow),
    /// No such repository row on that fleet.
    RepositoryAbsent,
    /// The workspace holds no fleet with that id.
    FleetAbsent,
    /// The fleet is archived and cannot be edited.
    FleetArchived,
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
    /// The fleet is archived and cannot be edited.
    FleetArchived,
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

    /// Inserts one repository row on an active caller transaction (used by
    /// atomic fleet creation so Turn 1 never launches without selected repos).
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn insert_in(
        connection: &mut PgConnection,
        id: &Uuid7,
        workspace: &Uuid7,
        fleet: &Uuid7,
        provider: &str,
        repository: &str,
        base_branch: Option<&str>,
    ) -> Result<Option<RepositoryRow>> {
        let inserted = sqlx::query_as::<_, StoredRepository>(repository_sql::INSERT_REPOSITORY)
            .bind(id)
            .bind(fleet)
            .bind(workspace)
            .bind(provider)
            .bind(repository)
            .bind(base_branch)
            .fetch_one(connection)
            .await
            .map_err(error::query(CONTEXT_ADD))?;
        Ok(inserted.into_row())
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
        let status: Option<String> = sqlx::query_scalar(repository_sql::LOCK_FLEET_STATUS)
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_ADD))?;
        match status.as_deref() {
            None => return Ok(AddRepositoryOutcome::FleetAbsent),
            Some(status) if status != ACTIVE_STATUS => {
                return Ok(AddRepositoryOutcome::FleetArchived);
            }
            Some(_) => {}
        }
        let existing_rows: Vec<RepositoryRow> =
            sqlx::query_as::<_, StoredRepository>(repository_sql::SELECT_FLEET_REPOSITORIES)
                .bind(fleet)
                .bind(workspace)
                .fetch_all(&mut *tx)
                .await
                .map_err(error::query(CONTEXT_ADD))?
                .into_iter()
                .filter_map(StoredRepository::into_row)
                .collect();
        let target_base = repository_basename(repository);
        let already_present = existing_rows.iter().any(|row| {
            row.provider.eq_ignore_ascii_case(provider)
                && row.repository.eq_ignore_ascii_case(repository)
        });
        if !already_present && existing_rows.len() >= MAX_FLEET_REPOSITORIES {
            return Ok(AddRepositoryOutcome::LimitReached);
        }
        let collides = existing_rows.iter().any(|row| {
            let same_repo = row.provider.eq_ignore_ascii_case(provider)
                && row.repository.eq_ignore_ascii_case(repository);
            !same_repo && repository_basename(&row.repository).eq_ignore_ascii_case(target_base)
        });
        if collides {
            return Ok(AddRepositoryOutcome::BasenameConflict);
        }
        sqlx::query(repository_sql::DELETE_REPOSITORY_BY_NAME)
            .bind(fleet)
            .bind(provider)
            .bind(repository)
            .execute(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_ADD))?;
        let inserted = Self::insert_in(
            &mut tx,
            &id,
            workspace,
            fleet,
            provider,
            repository,
            base_branch,
        )
        .await?;
        tx.commit().await.map_err(error::query(CONTEXT_ADD))?;
        Ok(inserted.map_or(
            AddRepositoryOutcome::FleetAbsent,
            AddRepositoryOutcome::Added,
        ))
    }

    /// Updates `base_branch` on one configured repository row in place.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn update(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        repository_id: &Uuid7,
        base_branch: Option<&str>,
    ) -> Result<UpdateRepositoryOutcome> {
        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(error::query(CONTEXT_UPDATE))?;
        let status: Option<String> = sqlx::query_scalar(repository_sql::LOCK_FLEET_STATUS)
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_UPDATE))?;
        match status.as_deref() {
            None => return Ok(UpdateRepositoryOutcome::FleetAbsent),
            Some(status) if status != ACTIVE_STATUS => {
                return Ok(UpdateRepositoryOutcome::FleetArchived);
            }
            Some(_) => {}
        }
        let updated = sqlx::query_as::<_, StoredRepository>(repository_sql::UPDATE_REPOSITORY)
            .bind(repository_id)
            .bind(fleet)
            .bind(base_branch)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_UPDATE))?;
        tx.commit().await.map_err(error::query(CONTEXT_UPDATE))?;
        Ok(updated.and_then(StoredRepository::into_row).map_or(
            UpdateRepositoryOutcome::RepositoryAbsent,
            UpdateRepositoryOutcome::Updated,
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
        let mut tx = connection
            .begin()
            .await
            .map_err(error::query(CONTEXT_REMOVE))?;
        let status: Option<String> = sqlx::query_scalar(repository_sql::LOCK_FLEET_STATUS)
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_REMOVE))?;
        match status.as_deref() {
            None => return Ok(RemoveRepositoryOutcome::FleetAbsent),
            Some(status) if status != ACTIVE_STATUS => {
                return Ok(RemoveRepositoryOutcome::FleetArchived);
            }
            Some(_) => {}
        }
        let (fleet_exists, removed): (bool, bool) =
            sqlx::query_as(repository_sql::DELETE_REPOSITORY)
                .bind(repository_id)
                .bind(fleet)
                .bind(workspace)
                .fetch_one(&mut *tx)
                .await
                .map_err(error::query(CONTEXT_REMOVE))?;
        tx.commit().await.map_err(error::query(CONTEXT_REMOVE))?;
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
