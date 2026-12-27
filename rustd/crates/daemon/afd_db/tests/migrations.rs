//! The migration list, held to the shape the migrator relies on.
//!
//! The integration half proves a fresh database ends up with the right rows.
//! This half proves the hand-written list in `afd_db::migration` is ordered,
//! one slot per file, each applying as its filename's number, and that every
//! `schema/*.sql` file has an entry.

use std::collections::BTreeSet;

use afd_db::migration::{MIGRATIONS, Migration};

/// Every `.sql` file in `schema/`, sorted, as `build.rs` found it at compile time.
const SCHEMA_FILES: &[&str] = include!(concat!(env!("OUT_DIR"), "/schema_files.rs"));

/// A schema file with no entry in the list never runs.
///
/// `include_str!` already refuses an entry with no file; this is the other
/// direction, which nothing else can see: a file dropped into `schema/` and
/// left out of `MIGRATIONS` builds, passes every other test, and is simply
/// never applied.
#[test]
fn test_every_schema_file_is_in_the_migration_list() {
    assert!(
        !SCHEMA_FILES.is_empty(),
        "build.rs read no schema file; the scan is broken, not the tree"
    );
    let listed: BTreeSet<&str> = MIGRATIONS.iter().map(Migration::name).collect();
    let unlisted: Vec<&str> = SCHEMA_FILES
        .iter()
        .copied()
        .filter(|file| !listed.contains(file))
        .collect();
    assert!(
        unlisted.is_empty(),
        "{unlisted:?} in schema/ with no `migration!` entry in afd_db::migration::MIGRATIONS; it would never run"
    );
}

/// Applied in ascending version order, which is dependency order: `1xx`
/// substrate before `2xx` identity before `5xx` fleets, because that is the
/// order an empty database must create them in.
#[test]
fn test_migrations_are_in_ascending_version_order() {
    let versions: Vec<i64> = MIGRATIONS.iter().map(Migration::version).collect();
    let mut sorted = versions.clone();
    sorted.sort_unstable();
    assert_eq!(versions, sorted, "the list is out of dependency order");

    let distinct: BTreeSet<i64> = versions.iter().copied().collect();
    assert_eq!(distinct.len(), versions.len(), "two files claim one slot");
}

/// The version derivation, run rather than compiled.
///
/// Every production call site is a `static` initialiser, so the build proves
/// every real filename derives correctly and nothing proves what the function
/// does with anything else. `version_from_name` is the same body called at
/// runtime, which is where the edges live.
#[test]
fn test_version_derivation_reads_the_leading_timestamp() {
    for (name, expected) in [
        ("20261108120000_schemas.sql", 20_261_108_120_000),
        (
            "20270301091500_fleet_events_priority.sql",
            20_270_301_091_500,
        ),
        ("29991231235959_last.sql", 29_991_231_235_959),
    ] {
        assert_eq!(
            afd_db::migration::version_from_name(name),
            expected,
            "{name} derived the wrong version"
        );
    }
}

/// A filename the derivation refuses is a BUILD failure, and this is what that
/// refusal looks like when the same code runs at runtime.
///
/// Checked through `catch_unwind`, because the refusal is a panic: in a
/// `static` initialiser it fails the build, which is the point, and there is no
/// other way to observe the same branch.
#[test]
fn test_version_derivation_refuses_a_name_without_a_timestamp() {
    for bad in [
        "schemas.sql",
        "1000_schemas.sql",
        "2026110812000_short.sql",
        "20261108120000schemas.sql",
        "20261308120000_no_month_13.sql",
        "20261100120000_no_day_0.sql",
        "20261108240000_no_hour_24.sql",
        "20261108126000_no_minute_60.sql",
        "20261108120060_no_second_60.sql",
        "1999123123595_old.sql",
        "",
    ] {
        let refused = std::panic::catch_unwind(|| afd_db::migration::version_from_name(bad));
        assert!(refused.is_err(), "{bad:?} was accepted as a schema version");
    }
}
