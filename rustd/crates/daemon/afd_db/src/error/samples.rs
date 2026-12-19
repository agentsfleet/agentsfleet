//! One error of every kind, for the tests that walk the whole surface.
//!
//! Split from `error.rs` so the type stays under the file cap with room for
//! the next kind; behind `test-util` because production builds have no use
//! for a sampler.

use std::time::Duration;

use super::{Error, ErrorKind, acquire_stalled, classify_acquire, query, unreachable_datastore};
use crate::config::{DbRole, PoolOverrides};

/// A slot the samples name: the first schema slot.
const SAMPLE_SLOT: i64 = 1000;
/// A slot no binary knows, for the schema-ahead sample.
const SAMPLE_UNKNOWN_SLOT: i64 = 9999;

/// A configuration refusal: `role`'s URL knob is unset.
///
/// The one door another crate's error samples wrap an `afd_db` failure
/// through, since every kind here is private: a refusal with no cause, whose
/// code is the datastore's.
#[must_use]
pub fn missing_url(role: DbRole) -> Error {
    Error::new(ErrorKind::MissingDatabaseUrl {
        knob: role.url_knob(),
    })
}

/// One error of every kind, for tests that walk the whole surface.
///
/// The M-TEST-UTIL seam, and the same argument as the mocked entropy in
/// `af_crypto`: `Display`, `code()` and `source()` are what a human reads
/// while something is already going wrong, and most of these kinds cannot be
/// provoked on demand from a test — a pool does not exhaust itself politely.
/// These are the values the production paths build, constructed directly.
#[must_use]
pub fn one_of_each_kind() -> Vec<(&'static str, Error)> {
    let mut samples = configuration();
    samples.extend(runtime());
    samples.extend(migration());
    for (label, value) in [
        ("invalid pool number", "not-a-number"),
        ("invalid pool budget", "0"),
    ] {
        let env = af_core::env::MapEnv::from_pairs([("DATABASE_POOL_SIZE", value)]);
        samples.extend(
            crate::config::PoolSettings::resolve(&env, DbRole::Api, PoolOverrides::default())
                .err()
                .map(|error| (label, error)),
        );
    }
    samples
}

fn configuration() -> Vec<(&'static str, Error)> {
    vec![
        (
            "missing url",
            Error::new(ErrorKind::MissingDatabaseUrl {
                knob: DbRole::Default.url_knob(),
            }),
        ),
        (
            "invalid url",
            Error::new(ErrorKind::InvalidDatabaseUrl {
                knob: DbRole::Default.url_knob(),
                source: Box::new(sqlx::Error::Configuration("invalid url".into())),
            }),
        ),
        (
            "invalid url scheme",
            Error::new(ErrorKind::InvalidDatabaseUrlScheme {
                knob: DbRole::Default.url_knob(),
            }),
        ),
        (
            "unreadable tls cert file",
            Error::new(ErrorKind::TlsCertFileUnreadable {
                knob: DbRole::Migrator.url_knob(),
                param: "sslrootcert",
                path: "/nonexistent/ca.pem".to_owned(),
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            }),
        ),
    ]
}

fn runtime() -> Vec<(&'static str, Error)> {
    vec![
        (
            "pool capacity",
            Error::new(ErrorKind::PoolCapacity {
                role: DbRole::Api.tag(),
                waited: Duration::from_secs(2),
            }),
        ),
        (
            "datastore unreachable",
            unreachable_datastore(DbRole::Default.tag(), Duration::from_secs(10)),
        ),
        (
            "acquire stalled",
            acquire_stalled(DbRole::Api.tag(), Duration::from_secs(2), 5, 20),
        ),
        (
            "datastore unavailable",
            classify_acquire(
                DbRole::Default.tag(),
                Duration::from_secs(2),
                sqlx::Error::PoolClosed,
            ),
        ),
        (
            "query",
            query("migrate.read_ledger", sqlx::Error::PoolClosed),
        ),
    ]
}

fn migration() -> Vec<(&'static str, Error)> {
    vec![
        (
            "migration failed",
            Error::new(ErrorKind::MigrationFailed {
                version: SAMPLE_SLOT,
                source: sqlx::Error::PoolClosed,
            }),
        ),
        (
            "lock unavailable",
            Error::new(ErrorKind::MigrationLockUnavailable {
                waited: Duration::from_secs(30),
            }),
        ),
        (
            "schema ahead",
            Error::new(ErrorKind::MigrationSchemaAhead {
                found: SAMPLE_UNKNOWN_SLOT,
            }),
        ),
        (
            "slot edited",
            Error::new(ErrorKind::MigrationEdited {
                version: SAMPLE_SLOT,
            }),
        ),
        (
            "migrator refused",
            Error::new(ErrorKind::MigrationRefused {
                source: sqlx::migrate::MigrateError::Dirty(SAMPLE_SLOT),
            }),
        ),
    ]
}
