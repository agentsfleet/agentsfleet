//! Postgres `memory.entries` operations for hybrid semantic + full-text recall
//! and transactional fact reconciliation under `memory_runtime`.

use af_core::id::Uuid7;
use af_crypto::digest::sha256;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;
use sqlx::Acquire as _;

use super::openai::ExistingFact;
use crate::backend::{BackendError, MemoryHit, MemoryScope};
use crate::window::SEMANTIC_CATEGORY;

const SEARCH_HYBRID: &str = include_str!("sql/search_hybrid.sql");
const SEARCH_FTS: &str = include_str!("sql/search_fts.sql");
const SEARCH_RELATED_FACTS: &str = include_str!("sql/search_related_facts.sql");
const SEARCH_RELATED_FACTS_FTS: &str = include_str!("sql/search_related_facts_fts.sql");
const LIST_FACTS: &str = include_str!("sql/list_facts.sql");
const INSERT_FACT: &str = include_str!("sql/insert_fact.sql");
const UPDATE_FACT: &str = include_str!("sql/update_fact.sql");
const DELETE_FACT: &str = include_str!("sql/delete_fact.sql");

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
        })
        .collect()
}

/// Commits all reconciled `ADD`/`UPDATE`/`DELETE` mutations in one transaction.
pub(super) async fn apply_mutations(
    database: &Db,
    entropy: &Entropy,
    scope: &MemoryScope,
    mutations: Vec<PreparedMutation>,
    now: Timestamp,
) -> Result<(), BackendError> {
    if mutations.is_empty() {
        return Ok(());
    }
    let mut connection = acquire(database).await?;
    let mut tx = begin_memory_tx(&mut connection).await?;
    let ts = jiff_sqlx::ToSqlx::to_sqlx(now);
    for mutation in mutations {
        match mutation {
            PreparedMutation::Insert {
                content,
                embedding,
                shared,
            } => {
                let id = entropy
                    .uuid7(now)
                    .map_err(|err| BackendError::Unavailable(err.to_string()))?;
                let key = format!("fact:{}", id.as_str());
                let hash = content_hash(&content);
                let result = sqlx::query(INSERT_FACT)
                    .bind(&id)
                    .bind(&scope.fleet_id)
                    .bind(&scope.workspace_id)
                    .bind(&key)
                    .bind(&content)
                    .bind(SEMANTIC_CATEGORY)
                    .bind(shared)
                    .bind(&embedding)
                    .bind(&hash)
                    .bind(ts)
                    .execute(&mut *tx)
                    .await;
                if let Err(err) = result {
                    if is_foreign_key_violation(&err) {
                        // Fleet or workspace was deleted while extraction ran; drop cleanly.
                        return Ok(());
                    }
                    return Err(db_err(err));
                }
            }
            PreparedMutation::Update {
                id,
                content,
                embedding,
                shared,
            } => {
                let hash = content_hash(&content);
                sqlx::query(UPDATE_FACT)
                    .bind(&id)
                    .bind(&scope.fleet_id)
                    .bind(&scope.workspace_id)
                    .bind(&content)
                    .bind(shared)
                    .bind(&embedding)
                    .bind(&hash)
                    .bind(ts)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
            PreparedMutation::Delete { id } => {
                sqlx::query(DELETE_FACT)
                    .bind(&id)
                    .bind(&scope.fleet_id)
                    .bind(&scope.workspace_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

fn content_hash(content: &str) -> String {
    let digest = sha256(content.trim().as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push(hex_nibble(byte >> 4));
        hex.push(hex_nibble(byte & 0x0f));
    }
    hex
}

fn hex_nibble(n: u8) -> char {
    char::from(if n < 10 {
        b'0'.saturating_add(n)
    } else {
        b'a'.saturating_add(n.saturating_sub(10))
    })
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

async fn acquire(
    database: &Db,
) -> Result<sqlx::pool::PoolConnection<sqlx::Postgres>, BackendError> {
    database
        .acquire()
        .await
        .map_err(|err| BackendError::Unavailable(err.to_string()))
}

async fn begin_memory_tx(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
) -> Result<sqlx::Transaction<'_, sqlx::Postgres>, BackendError> {
    let mut tx = connection.begin().await.map_err(db_err)?;
    sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    Ok(tx)
}

fn is_foreign_key_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|code| code == "23503")
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a `Result::map_err` adapter across every sqlx call"
)]
pub(super) fn db_err(err: sqlx::Error) -> BackendError {
    BackendError::Unavailable(err.to_string())
}
