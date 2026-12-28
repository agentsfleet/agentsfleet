//! The Postgres store's reads: the load input, recall, and the operator
//! page.

use af_wire::memory::Visibility;
use afd_db::statement::Bound;
use sqlx::{FromRow as _, PgConnection};

use super::{Failure, PgStore, page, record};
use crate::error::Result;
use crate::page::{After, View};
use crate::record::{Owner, Record};
use crate::sql;

/// Statement names, for the context a query failure carries.
const CONTEXT_LIST: &str = "memory list";
const CONTEXT_RECALL: &str = "memory recall";

/// One entry returned by `memory.window(...)` together with its writer's name.
#[derive(Debug, sqlx::FromRow)]
struct WindowRow {
    fleet_id: af_core::id::Uuid7,
    writer_fleet_name: Option<String>,
    key: String,
    content: String,
    category: String,
    workspace_visible: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    created_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    updated_at: jiff::Timestamp,
}

/// One loaded window entry with the writer fleet's display name for shared rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowEntry {
    /// The memory record returned by `memory.window(...)`.
    pub record: Record,
    /// Writer fleet display name for shared rows (empty for own rows).
    pub writer_fleet_name: String,
}

/// Runs `statement` and reads every row it returns.
async fn fetch(
    connection: &mut PgConnection,
    statement: Bound<'_>,
    failure: Failure,
) -> Result<Vec<Record>> {
    statement
        .fetch_all(&mut *connection)
        .await
        .map_err(|source| failure.raise(source))?
        .iter()
        .map(|row| record(row, failure))
        .collect()
}

impl PgStore {
    /// Every entry `owner.fleet` holds, newest first; then, when `reads`, the
    /// workspace-visible entries other fleets in `owner.workspace` hold, newest
    /// first.
    ///
    /// # Errors
    /// The database cannot answer.
    pub async fn window(&self, owner: Owner<'_>, reads: bool) -> Result<Vec<Record>> {
        let rows = self.window_named(owner, reads).await?;
        Ok(rows.into_iter().map(|entry| entry.record).collect())
    }

    /// As [`Self::window`], also carrying each shared entry's writer fleet
    /// name from `memory.window(...)` in one autocommit statement.
    pub(crate) async fn window_named(
        &self,
        owner: Owner<'_>,
        reads: bool,
    ) -> Result<Vec<WindowEntry>> {
        let mut connection = self.database.acquire().await?;
        Self::window_named_on(&mut connection, owner, reads).await
    }

    /// Runs [`Self::window_named`] over a caller-held connection on the same pool.
    pub(crate) async fn window_named_on(
        connection: &mut PgConnection,
        owner: Owner<'_>,
        reads: bool,
    ) -> Result<Vec<WindowEntry>> {
        let failure = Failure::Runner(CONTEXT_LIST);
        let rows = sqlx::query(sql::SELECT_WINDOW)
            .bind(owner.fleet)
            .bind(owner.workspace)
            .bind(reads)
            .fetch_all(&mut *connection)
            .await
            .map_err(|source| failure.raise(source))?;
        rows.iter()
            .map(|row| {
                let decoded = WindowRow::from_row(row).map_err(|source| failure.raise(source))?;
                Ok(WindowEntry {
                    writer_fleet_name: decoded.writer_fleet_name.unwrap_or_default(),
                    record: Record {
                        fleet: decoded.fleet_id,
                        key: decoded.key,
                        content: decoded.content,
                        category: decoded.category,
                        visibility: if decoded.workspace_visible {
                            Visibility::Workspace
                        } else {
                            Visibility::Fleet
                        },
                        created_at: decoded.created_at,
                        updated_at: decoded.updated_at,
                    },
                })
            })
            .collect()
    }

    /// Entries whose key or content holds `query`, ignoring case: the fleet's
    /// own and, when `reads`, other fleets' shared ones; key matches first, then
    /// newest first, at most `limit` of each.
    ///
    /// # Errors
    /// The database cannot answer.
    pub async fn search(
        &self,
        owner: Owner<'_>,
        reads: bool,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Record>> {
        let failure = Failure::Runner(CONTEXT_RECALL);
        let pattern = page::pattern(query);
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.as_memory_role(failure, async |connection| {
            let own = sqlx::query(sql::SEARCH_OWN)
                .bind(owner.fleet)
                .bind(pattern.as_str())
                .bind(limit)
                .bind(owner.workspace);
            let mut rows = fetch(connection, own, failure).await?;
            if reads {
                let shared = sqlx::query(sql::SEARCH_SHARED)
                    .bind(owner.workspace)
                    .bind(owner.fleet)
                    .bind(pattern.as_str())
                    .bind(limit);
                rows.extend(fetch(connection, shared, failure).await?);
            }
            Ok(rows)
        })
        .await
    }

    /// One operator page under `view`, newest-created first, holding other
    /// fleets' shared entries too when `reads`.
    ///
    /// # Errors
    /// The database cannot answer.
    pub async fn page(
        &self,
        owner: Owner<'_>,
        reads: bool,
        view: View<'_>,
        after: Option<After<'_>>,
        limit: i64,
    ) -> Result<Vec<Record>> {
        let failure = Failure::Operator(view.detail());
        // Built before the pipeline so the pattern outlives every borrow the
        // statement holds.
        let filter = page::filter(view);
        let shared = reads.then_some(owner.workspace);
        self.as_memory_role(failure, async |connection| {
            let mut statement = sqlx::query(page::statement(view, after.is_some()))
                .bind(owner.fleet)
                .bind(shared);
            if let Some(value) = filter.as_deref() {
                statement = statement.bind(value);
            }
            if let Some(boundary) = after {
                statement = statement
                    .bind(jiff_sqlx::ToSqlx::to_sqlx(boundary.created_at))
                    .bind(boundary.key)
                    .bind(boundary.fleet);
            }
            fetch(connection, statement.bind(limit), failure).await
        })
        .await
    }
}
