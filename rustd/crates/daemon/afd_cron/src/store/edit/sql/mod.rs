//! Statements for conditional (`If-Match`) schedule edits.

/// Replaces intent fields and bumps `resource_version` under the row lock.
pub(super) const UPDATE: &str = include_str!("update.sql");
