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

/// Begin a transaction and assume `memory_runtime` in one wire round-trip.
///
/// Declared as a Rust constant rather than a `.sql` file because `PREPARE`
/// rejects multi-statement SQL; Postgres restores the role on `COMMIT` or
/// `ROLLBACK`.
pub(crate) const BEGIN_MEMORY_ROLE: &str = "BEGIN; SET LOCAL ROLE memory_runtime";

/// Begin a transaction, assume `memory_runtime`, and enable relaxed HNSW
/// iterative scanning in one wire round-trip.
pub(crate) const BEGIN_MEMORY_ROLE_HNSW: &str =
    "BEGIN; SET LOCAL ROLE memory_runtime; SET LOCAL hnsw.iterative_scan = relaxed_order";

/// Locks a fleet row against concurrent deletion before switching into
/// `memory_runtime` to write `memory.entries` or `memory.ingest_jobs`.
///
/// `$1` fleet, `$2` workspace.
pub(crate) const LOCK_FLEET_KEY_SHARE: &str = include_str!("lock_fleet_key_share.sql");

/// Upsert a deduplicated batch of entries for one fleet in one statement.
///
/// The stable `(fleet_id, key)` pair is the fleet's own overwrite mechanism —
/// a repeated key replaces rather than accumulates, which is what bounds a
/// fleet's memory growth.
///
/// `$1` row ids, `$2` keys, `$3` contents, `$4` categories, `$5` fleet,
/// `$6` workspace, `$7` workspace-visible flags, `$8` now.
pub(crate) const UPSERT_ENTRY: &str = include_str!("upsert_entry.sql");

/// A fleet's memory window (own entries followed by optional shared workspace
/// entries with writer fleet names), read in one round trip through
/// `memory.window(...)`.
///
/// `$1` fleet, `$2` workspace, `$3` reads shared workspace entries.
pub(crate) const SELECT_WINDOW: &str = include_str!("select_window.sql");

/// A fleet's own matching entries followed, when `$5` is true, by other
/// fleets' shared matching entries, key matches first, at most `$4` of each.
///
/// `ESCAPE '\'` is load-bearing: the caller escapes `%`, `_` and `\`, so a
/// literal wildcard matches that character rather than every row.
///
/// `$1` fleet, `$2` workspace, `$3` the escaped pattern, `$4` per-bucket limit,
/// `$5` include shared workspace entries.
pub(crate) const SEARCH: &str = include_str!("search.sql");

/// Forget one key — the fleet's own row and never another's.
///
/// `RETURNING content` separates a real deletion from a no-op, so the caller can
/// answer 404 for a key the fleet was never holding, and tells the turns still
/// to be saved what was forgotten.
///
/// `$1` fleet, `$2` key.
pub(crate) const DELETE_ENTRY_BY_KEY: &str = include_str!("delete_entry_by_key.sql");
