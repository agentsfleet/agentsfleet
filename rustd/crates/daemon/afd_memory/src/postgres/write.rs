//! The Postgres store's writes: a push's upsert with its sweep, and the
//! operator's forget.

use std::collections::HashMap;

use af_core::id::Uuid7;
use af_wire::memory::MemoryDelta;
use jiff::Timestamp;
use sqlx::{Acquire as _, PgConnection};

use super::{Failure, PgStore};
use crate::error::Result;
use crate::error::detail::FORGET_FAILED;
use crate::record::{Housekept, Owner};
use crate::sql;
use crate::window::{DAILY_CATEGORY, DAILY_RETENTION};

/// Statement names, for the context a query failure carries.
const CONTEXT_UPSERT: &str = "memory upsert";
const CONTEXT_SWEEP: &str = "memory daily sweep";

impl PgStore {
    /// Writes each entry under `owner.fleet` at `now`, replacing what its key
    /// held, then sweeps expired scratch notes, in one transaction.
    ///
    /// # Errors
    /// The database cannot take the write; none of it lands.
    pub async fn upsert(
        &self,
        owner: Owner<'_>,
        entries: &[&MemoryDelta<'_>],
        now: Timestamp,
    ) -> Result<Housekept> {
        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(crate::error::query("begin memory capture"))?;
        sqlx::query(include_str!("../sql/lock_capture.sql"))
            .bind(owner.fleet)
            .fetch_optional(&mut *tx)
            .await
            .map_err(crate::error::query(CONTEXT_UPSERT))?;
        let housekept = self.upsert_on(&mut tx, owner, entries, now).await?;
        tx.commit()
            .await
            .map_err(crate::error::query(CONTEXT_UPSERT))?;
        Ok(housekept)
    }

    /// Writes under a caller-owned transaction holding the fleet row lock.
    pub(crate) async fn upsert_on(
        &self,
        connection: &mut PgConnection,
        owner: Owner<'_>,
        entries: &[&MemoryDelta<'_>],
        now: Timestamp,
    ) -> Result<Housekept> {
        sqlx::query(sql::ASSUME_MEMORY_ROLE)
            .execute(&mut *connection)
            .await
            .map_err(|source| Failure::Runner(CONTEXT_UPSERT).role(source))?;
        if !entries.is_empty() {
            let mut last_index: HashMap<&str, usize> = HashMap::with_capacity(entries.len());
            for (index, delta) in entries.iter().enumerate() {
                last_index.insert(delta.key.as_ref(), index);
            }
            let unique = last_index.len();
            let mut ids: Vec<Uuid7> = Vec::with_capacity(unique);
            let mut keys: Vec<&str> = Vec::with_capacity(unique);
            let mut contents: Vec<&str> = Vec::with_capacity(unique);
            let mut categories: Vec<&str> = Vec::with_capacity(unique);
            let mut visibles: Vec<bool> = Vec::with_capacity(unique);
            for (index, delta) in entries.iter().enumerate() {
                if last_index.get(delta.key.as_ref()).copied() == Some(index) {
                    ids.push(self.entropy.uuid7(now)?);
                    keys.push(delta.key.as_ref());
                    contents.push(delta.content.as_ref());
                    categories.push(delta.category.as_ref());
                    visibles.push(delta.visibility.is_workspace());
                }
            }
            sqlx::query(sql::UPSERT_ENTRY)
                .bind(&ids)
                .bind(&keys)
                .bind(&contents)
                .bind(&categories)
                .bind(owner.fleet)
                .bind(owner.workspace)
                .bind(&visibles)
                .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
                .execute(&mut *connection)
                .await
                .map_err(|source| Failure::Runner(CONTEXT_UPSERT).raise(source))?;
        }
        let swept = sqlx::query(sql::DELETE_AGED_IN_CATEGORY)
            .bind(owner.fleet)
            .bind(DAILY_CATEGORY)
            .bind(jiff_sqlx::ToSqlx::to_sqlx(af_core::clock::before(
                now,
                DAILY_RETENTION,
            )))
            .execute(&mut *connection)
            .await
            .map_err(|source| Failure::Runner(CONTEXT_SWEEP).raise(source))?
            .rows_affected();
        sqlx::query(include_str!("../sql/restore_api_role.sql"))
            .execute(connection)
            .await
            .map_err(|source| Failure::Runner(CONTEXT_UPSERT).role(source))?;
        Ok(Housekept { swept })
    }

    /// Removes the fleet's own entry under `key`; whether there was one.
    ///
    /// The transaction commits BEFORE the verdict is read: answering from inside
    /// it would drop the transaction on the not-found path and roll back nothing,
    /// but on the deleted path it would roll the delete back. Another fleet's
    /// entry under the same key is never touched.
    ///
    /// # Errors
    /// The database cannot answer.
    pub async fn forget(&self, owner: Owner<'_>, key: &str) -> Result<bool> {
        let failure = Failure::Operator(FORGET_FAILED);
        self.as_memory_role(failure, async |connection| {
            let forgotten = sqlx::query(sql::DELETE_ENTRY_BY_KEY)
                .bind(owner.fleet)
                .bind(key)
                .fetch_optional(&mut *connection)
                .await
                .map_err(|source| failure.raise(source))?;
            Ok(forgotten.is_some())
        })
        .await
    }
}
