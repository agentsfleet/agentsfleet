//! `memory.entries` — every statement the Postgres store runs, each a `.sql`
//! file beside this module and checked against the rebuilt schema by
//! `afd_db`'s `test_every_sql_file_prepares`.
//!
//! [`ASSUME_MEMORY_ROLE`] is `SET LOCAL` rather than `SET`: Postgres restores
//! the role at COMMIT or ROLLBACK, so there is no reset to fail and no
//! connection can return to the pool running as `memory_runtime`.
//!
//! Every read returns the same seven columns in the same order — writer, key,
//! content, category, visibility, created, updated — so one decoder reads them
//! all. A fleet's own rows lead each predicate with `fleet_id`; a shared read
//! leads with `workspace_id` and is served by the partial shared index.

/// Take the role that may write memory, for this transaction only.
pub(crate) const ASSUME_MEMORY_ROLE: &str = include_str!("assume_memory_role.sql");

/// Upsert a deduplicated batch of entries for one fleet in one statement.
///
/// The stable `(fleet_id, key)` pair is the fleet's own overwrite mechanism —
/// a repeated key replaces rather than accumulates, which is what bounds a
/// fleet's memory growth.
///
/// `$1` row ids, `$2` keys, `$3` contents, `$4` categories, `$5` fleet,
/// `$6` workspace, `$7` workspace-visible flags, `$8` now.
pub(crate) const UPSERT_ENTRY: &str = include_str!("upsert_entry.sql");

/// Retention sweep for one category — scratch notes older than a cutoff.
///
/// `$1` fleet, `$2` category, `$3` cutoff.
pub(crate) const DELETE_AGED_IN_CATEGORY: &str = include_str!("delete_aged_in_category.sql");

/// A fleet's memory window (own entries followed by optional shared workspace
/// entries with writer fleet names), read in one round trip through
/// `memory.window(...)`.
///
/// `$1` fleet, `$2` workspace, `$3` reads shared workspace entries.
pub(crate) const SELECT_WINDOW: &str = include_str!("select_window.sql");

/// A fleet's own entries matching a pattern, key matches first.
///
/// `ESCAPE '\'` is load-bearing: the caller escapes `%`, `_` and `\`, so a
/// literal wildcard matches that character rather than every row.
///
/// `$1` fleet, `$2` the escaped pattern, `$3` limit.
pub(crate) const SEARCH_OWN: &str = include_str!("search_own.sql");

/// Other fleets' shared entries matching a pattern, key matches first.
///
/// `$1` workspace, `$2` the reading fleet, `$3` the escaped pattern, `$4` limit.
pub(crate) const SEARCH_SHARED: &str = include_str!("search_shared.sql");

/// Forget one key — the fleet's own row and never another's.
///
/// `RETURNING key` separates a real deletion from a no-op, so the caller can
/// answer 404 for a key the fleet was never holding.
///
/// `$1` fleet, `$2` key.
pub(crate) const DELETE_ENTRY_BY_KEY: &str = include_str!("delete_entry_by_key.sql");
