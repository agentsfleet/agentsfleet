//! SQL statements for `fleet.repositories`.

/// Lists configured checkout repositories for one fleet, oldest first.
/// `$1` `fleet_id`, `$2` `workspace_id`.
pub(crate) const SELECT_FLEET_REPOSITORIES: &str = include_str!("select_fleet_repositories.sql");

/// Removes any existing row for `(fleet_id, provider, repository)` before re-insert.
/// `$1` `fleet_id`, `$2` `workspace_id`, `$3` provider, `$4` repository.
pub(crate) const DELETE_REPOSITORY_BY_NAME: &str = include_str!("delete_repository_by_name.sql");

/// Inserts one checkout repository row on a fleet.
/// `$1` id, `$2` `fleet_id`, `$3` `workspace_id`, `$4` provider, `$5` repository, `$6` `base_branch`.
pub(crate) const INSERT_REPOSITORY: &str = include_str!("insert_repository.sql");

/// Removes one configured checkout repository by row id.
/// `$1` `repository_id`, `$2` `fleet_id`, `$3` `workspace_id`.
pub(crate) const DELETE_REPOSITORY: &str = include_str!("delete_repository.sql");
