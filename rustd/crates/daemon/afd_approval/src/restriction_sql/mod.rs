//! SQL statements for `fleet.access_restrictions` and its restore cards.

/// Every active restriction on a fleet (with any open restore card id), newest first.
/// `$1` `fleet_id`, `$2` `workspace_id`.
pub(crate) const SELECT_FLEET_RESTRICTIONS: &str = include_str!("select_fleet_restrictions.sql");

/// Inserts a restriction idempotently without UPDATE (append-only table).
/// `$1` id, `$2` `fleet_id`, `$3` `workspace_id`, `$4` namespace, `$5` name, `$6` actor.
pub(crate) const INSERT_RESTRICTION: &str = include_str!("insert_restriction.sql");

/// Deletes a restriction and atomically resolves any open restore card for it.
/// `$1` `restriction_id`, `$2` `fleet_id`, `$3` `workspace_id`, `$4` `approved_status`,
/// `$5` resolver, `$6` `approval_type`, `$7` `archived_fleet_status`.
pub(crate) const RESTORE_RESTRICTION: &str = include_str!("restore_restriction.sql");

/// Raises at most one open human restore card when a restriction row exists.
pub(crate) const REQUEST_RESTORE: &str = include_str!("request_restore.sql");

/// Whether `(fleet_id, resource_namespace, resource_name)` is restricted.
pub(crate) const CHECK_RESTRICTED: &str = include_str!("check_restricted.sql");
