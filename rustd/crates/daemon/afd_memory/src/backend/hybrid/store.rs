//! Postgres `memory.entries` operations for hybrid semantic + full-text recall
//! and transactional fact reconciliation under `memory_runtime`.

use af_core::id::Uuid7;
use afd_db::Db;
use sqlx::Acquire as _;

pub(super) use super::mutations::apply_mutations;
use super::openai::ExistingFact;
use crate::backend::{BackendError, MemoryHit, MemoryScope};
use crate::window::SEMANTIC_CATEGORY;

const SEARCH_HYBRID: &str = include_str!("sql/search_hybrid.sql");
const SEARCH_FTS: &str = include_str!("sql/search_fts.sql");
const SEARCH_RELATED_FACTS: &str = include_str!("sql/search_related_facts.sql");
const SEARCH_RELATED_FACTS_FTS: &str = include_str!("sql/search_related_facts_fts.sql");
const LIST_FACTS: &str = include_str!("sql/list_facts.sql");
const SET_HNSW_ITERATIVE_SCAN: &str = include_str!("sql/set_hnsw_iterative_scan.sql");

#[derive(sqlx::FromRow)]
struct SearchRow {
    key: String,
    content: String,
    fleet_id: Uuid7,
    workspace_visible: bool,
    score: f64,
}

#[derive(sqlx::FromRow)]
struct FactRow {
    id: Uuid7,
    content: String,
    updated_at: jiff_sqlx::Timestamp,
}

/// Prepared mutation ready to commit into `memory.entries`.
pub(super) enum PreparedMutation {
    Insert {
        content: String,
        embedding: String,
        shared: bool,
    },
    Update {
        id: Uuid7,
        content: String,
        embedding: String,
        shared: bool,
    },
    Delete {
        id: Uuid7,
    },
}

/// Runs Reciprocal Rank Fusion over `pgvector` HNSW cosine + `GIN` `tsvector` search.
pub(super) async fn search_hybrid(
    database: &Db,
    scope: &MemoryScope,
    query: &str,
    embedding_literal: &str,
    limit: usize,
) -> Result<Vec<MemoryHit>, BackendError> {
    let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(10);
    let candidate_limit = (limit_i64.saturating_mul(4)).clamp(20, 100);
    let mut connection = acquire(database).await?;
    let mut tx = begin_memory_tx(&mut connection).await?;
    let rows = sqlx::query_as::<_, SearchRow>(SEARCH_HYBRID)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(scope.include_shared)
        .bind(embedding_literal)
        .bind(candidate_limit)
        .bind(query)
        .bind(limit_i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(rows.into_iter().map(row_to_hit).collect())
}

/// Fallback full-text `GIN` search when embeddings are unavailable or timed out.
pub(super) async fn search_fts(
    database: &Db,
    scope: &MemoryScope,
    query: &str,
    limit: usize,
) -> Result<Vec<MemoryHit>, BackendError> {
    let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(10);
    let mut connection = acquire(database).await?;
    let mut tx = begin_memory_tx(&mut connection).await?;
    let rows = sqlx::query_as::<_, SearchRow>(SEARCH_FTS)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(scope.include_shared)
        .bind(query)
        .bind(limit_i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(rows.into_iter().map(row_to_hit).collect())
}

/// Loads up to `limit` existing semantic facts owned by `scope.fleet_id`, newest first.
pub(super) async fn list_facts(
    database: &Db,
    scope: &MemoryScope,
    limit: usize,
) -> Result<Vec<ExistingFact>, BackendError> {
    let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(30);
    let mut connection = acquire(database).await?;
    let mut tx = begin_memory_tx(&mut connection).await?;
    let rows = sqlx::query_as::<_, FactRow>(LIST_FACTS)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(SEMANTIC_CATEGORY)
        .bind(limit_i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(fact_rows_to_existing(rows))
}

/// Loads up to `limit` semantic facts most related to `query` via hybrid vector + `GIN` RRF.
pub(super) async fn search_related_facts(
    database: &Db,
    scope: &MemoryScope,
    query: &str,
    embedding_literal: &str,
    limit: usize,
) -> Result<Vec<ExistingFact>, BackendError> {
    let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(15);
    let candidate_limit = (limit_i64.saturating_mul(4)).clamp(20, 100);
    let mut connection = acquire(database).await?;
    let mut tx = begin_memory_tx(&mut connection).await?;
    let rows = sqlx::query_as::<_, FactRow>(SEARCH_RELATED_FACTS)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(SEMANTIC_CATEGORY)
        .bind(embedding_literal)
        .bind(query)
        .bind(candidate_limit)
        .bind(limit_i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(fact_rows_to_existing(rows))
}

/// Loads up to `limit` semantic facts matching `query` via Postgres `GIN` full-text search.
pub(super) async fn search_related_facts_fts(
    database: &Db,
    scope: &MemoryScope,
    query: &str,
    limit: usize,
) -> Result<Vec<ExistingFact>, BackendError> {
    let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(15);
    let mut connection = acquire(database).await?;
    let mut tx = begin_memory_tx(&mut connection).await?;
    let rows = sqlx::query_as::<_, FactRow>(SEARCH_RELATED_FACTS_FTS)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(SEMANTIC_CATEGORY)
        .bind(query)
        .bind(limit_i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(fact_rows_to_existing(rows))
}

fn fact_rows_to_existing(rows: Vec<FactRow>) -> Vec<ExistingFact> {
    rows.into_iter()
        .map(|row| ExistingFact {
            id: row.id,
            content: row.content,
            updated_at: row.updated_at.to_jiff(),
        })
        .collect()
}

fn row_to_hit(row: SearchRow) -> MemoryHit {
    MemoryHit {
        id: row.key,
        content: row.content,
        score: row.score,
        writer_fleet_id: Some(row.fleet_id.as_str().to_owned()),
        shared: row.workspace_visible,
    }
}

pub(super) async fn acquire(
    database: &Db,
) -> Result<sqlx::pool::PoolConnection<sqlx::Postgres>, BackendError> {
    database
        .acquire()
        .await
        .map_err(|err| BackendError::Unavailable(err.to_string()))
}

pub(super) async fn begin_memory_tx(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
) -> Result<sqlx::Transaction<'_, sqlx::Postgres>, BackendError> {
    let mut tx = connection.begin().await.map_err(db_err)?;
    sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    sqlx::query(SET_HNSW_ITERATIVE_SCAN)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    Ok(tx)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a `Result::map_err` adapter across every sqlx call"
)]
pub(super) fn db_err(err: sqlx::Error) -> BackendError {
    // The turn's own fault only when Postgres refused its data (classes 22 and
    // 23) or a row it named is gone. A failover, a lost connection or a missing
    // privilege passes, so the turn is tried again.
    let refused = matches!(err, sqlx::Error::RowNotFound)
        || err
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .is_some_and(|code| code.starts_with("22") || code.starts_with("23"));
    if refused {
        BackendError::BadResponse(err.to_string())
    } else {
        BackendError::Unavailable(err.to_string())
    }
}
