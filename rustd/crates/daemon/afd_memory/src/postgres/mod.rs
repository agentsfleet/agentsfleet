//! The Postgres store: the window, the upsert with its sweep, recall,
//! the operator page, and forget. Reads live in `read`, writes in `write`.
//!
//! A store holds rows and answers for them; it decides nothing about who may
//! read or publish. [`crate::Memories`] reads the grants from `fleet.fleets` and
//! passes them in as `reads`, so a query enforces a grant by honouring one flag.
//!
//! # The role switch is a transaction, not a pair of statements
//!
//! `memory.entries` is written as `memory_runtime`, a role the api pool
//! does not otherwise hold. `SET LOCAL ROLE` inside a transaction is restored
//! by Postgres at COMMIT or ROLLBACK — including the rollback a dropped
//! transaction performs — so a pooled connection recovers its role on either path.
//! Reads and forgets use [`PgStore::as_memory_role`]. Capture borrows the caller's
//! transaction, switches to `memory_runtime` via `SET LOCAL ROLE` when writing
//! entries, and restores `api_runtime` afterwards so the caller can keep querying
//! `api_runtime` tables before `COMMIT` or `ROLLBACK`.

mod page;
mod read;
mod write;

pub use self::read::WindowEntry;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::memory::Visibility;
use afd_db::Db;
use sqlx::postgres::PgRow;
use sqlx::{Connection as _, FromRow as _, PgConnection};

use crate::error::detail::ROLE_SWITCH;
use crate::error::{Error, Result, query, unavailable};
use crate::record::Record;
use crate::sql;

/// The durable memory store, over the api-role pool.
#[derive(Debug, Clone)]
pub struct PgStore {
    pub(crate) database: Db,
    entropy: Entropy,
}

/// How a refused statement is reported, chosen by who asked.
///
/// The runner plane's verbs answer the internal database codes they always
/// have; the operator surface answers `UZ-MEM-003` with a sentence naming the
/// operation.
#[derive(Debug, Clone, Copy)]
enum Failure {
    /// A runner-plane statement, named for the log.
    Runner(&'static str),
    /// An operator statement, with the sentence its 503 carries.
    Operator(&'static str),
}

impl Failure {
    /// `source` as this caller's failure.
    fn raise(self, source: sqlx::Error) -> Error {
        match self {
            Self::Runner(context) => query(context)(source),
            Self::Operator(detail) => unavailable(detail)(source),
        }
    }

    /// The role switch's failure, which the operator surface names apart.
    fn role(self, source: sqlx::Error) -> Error {
        match self {
            Self::Runner(context) => query(context)(source),
            Self::Operator(_detail) => unavailable(ROLE_SWITCH)(source),
        }
    }

    /// Maps a batched `BEGIN; SET LOCAL ROLE` failure: role-privilege or
    /// invalid-role errors (`42501` / `22023`) report the role switch, while
    /// connection or backend failures report the operation itself.
    fn begin_role(self, source: sqlx::Error) -> Error {
        if is_role_switch_error(&source) {
            self.role(source)
        } else {
            self.raise(source)
        }
    }
}

/// Whether `source` is Postgres refusing `SET LOCAL ROLE` (`42501` insufficient
/// privilege or `22023` invalid role parameter) rather than a transport or
/// backend failure.
fn is_role_switch_error(source: &sqlx::Error) -> bool {
    source
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|code| matches!(code.as_ref(), "42501" | "22023"))
}

impl PgStore {
    /// A store reading and writing through `database`.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self { database, entropy }
    }

    /// Runs `work` inside one transaction under the memory role, committing
    /// only when it succeeds.
    async fn as_memory_role<T>(
        &self,
        failure: Failure,
        work: impl AsyncFnOnce(&mut PgConnection) -> Result<T>,
    ) -> Result<T> {
        let mut connection = self.database.acquire().await?;
        let mut transaction = connection
            .begin_with(sql::BEGIN_MEMORY_ROLE)
            .await
            .map_err(|source| failure.begin_role(source))?;
        let value = work(&mut transaction).await?;
        transaction
            .commit()
            .await
            .map_err(|source| failure.raise(source))?;
        Ok(value)
    }
}

/// The seven columns every read returns, by name.
#[derive(Debug, sqlx::FromRow)]
struct EntryRow {
    fleet_id: Uuid7,
    key: String,
    content: String,
    category: String,
    workspace_visible: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    created_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    updated_at: jiff::Timestamp,
}

/// One row of the seven-column read every statement shares.
fn record(row: &PgRow, failure: Failure) -> Result<Record> {
    let row = EntryRow::from_row(row).map_err(|source| failure.raise(source))?;
    Ok(Record {
        fleet: row.fleet_id.clone(),
        key: row.key,
        content: row.content,
        category: row.category,
        visibility: if row.workspace_visible {
            Visibility::Workspace
        } else {
            Visibility::Fleet
        },
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
