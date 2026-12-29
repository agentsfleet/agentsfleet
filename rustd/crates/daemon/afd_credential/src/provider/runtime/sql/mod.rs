//! Lock-free single-statement MVCC reads for runtime provider resolution.
//!
//! Each `.sql` file beside this module is checked against the rebuilt schema by
//! `afd_fleet`'s `test_every_sql_file_prepares`. Both project the same
//! registration columns as [`super::super::registered`] alongside `meta_kind`
//! and the sealed vault envelope columns so one autocommit statement reads
//! metadata, active pricing, catalogue revision, and ciphertext at one
//! consistent PostgreSQL MVCC snapshot without `FOR SHARE` row locks or
//! transaction control round trips.

/// One tenant registry entry, priced, with its credential's kind and sealed
/// envelope from the same MVCC snapshot.
///
/// `$1` owner tenant, `$2` tenant model entry id (`UUIDv7`).
pub(super) const RESOLVE_ENTRY: &str = include_str!("resolve_entry.sql");

/// The active platform default, priced, with its cache witnesses, price window
/// span, credential kind, and sealed envelope from the same MVCC snapshot.
///
/// `$1` owner tenant, `$2` milliseconds per second.
pub(super) const RESOLVE_PLATFORM: &str = include_str!("resolve_platform.sql");
