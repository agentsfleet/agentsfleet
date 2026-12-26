//! SQL statements for `fleet.repositories`.

/// Locks a fleet and its chat thread, returning the fleet's status if present.
/// `$1` `fleet_id`, `$2` `workspace_id`.
pub(crate) const LOCK_FLEET_STATUS: &str = include_str!("lock_fleet_status.sql");

/// Lists configured checkout repositories for one fleet, oldest first.
/// `$1` `fleet_id`, `$2` `workspace_id`.
pub(crate) const SELECT_FLEET_REPOSITORIES: &str = include_str!("select_fleet_repositories.sql");

/// Removes any existing row for `(fleet_id, provider, lower(repository))` before re-insert.
/// `$1` `fleet_id`, `$2` provider, `$3` repository.
pub(crate) const DELETE_REPOSITORY_BY_NAME: &str = include_str!("delete_repository_by_name.sql");

/// Inserts one checkout repository row on a fleet.
/// `$1` id, `$2` `fleet_id`, `$3` `workspace_id`, `$4` provider, `$5` repository, `$6` `base_branch`.
pub(crate) const INSERT_REPOSITORY: &str = include_str!("insert_repository.sql");

/// Updates `base_branch` on one configured checkout repository row.
/// `$1` `repository_id`, `$2` `fleet_id`, `$3` `base_branch`.
pub(crate) const UPDATE_REPOSITORY: &str = include_str!("update_repository.sql");

/// Removes one configured checkout repository by row id.
/// `$1` `repository_id`, `$2` `fleet_id`, `$3` `workspace_id`.
pub(crate) const DELETE_REPOSITORY: &str = include_str!("delete_repository.sql");
