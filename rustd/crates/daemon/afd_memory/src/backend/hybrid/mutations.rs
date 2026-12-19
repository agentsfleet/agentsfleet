//! Batched `ADD`/`UPDATE`/`DELETE` mutations on `memory.entries` under `memory_runtime`.

use af_core::id::Uuid7;
use af_crypto::digest::sha256;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;

use super::store::{PreparedMutation, acquire, begin_memory_tx, db_err};
use crate::backend::{BackendError, MemoryScope};
use crate::window::SEMANTIC_CATEGORY;

const INSERT_FACT: &str = include_str!("sql/insert_fact.sql");
const UPDATE_FACT: &str = include_str!("sql/update_fact.sql");
const DELETE_FACT: &str = include_str!("sql/delete_fact.sql");
const FK_ENTRIES_FLEET_WORKSPACE: &str = "fk_entries_fleet_workspace";

/// Commits all reconciled `ADD`/`UPDATE`/`DELETE` mutations in one transaction
/// using at most three batched statements (one per operation kind).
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
    let (inserts, updates, deletes) = partition_mutations(entropy, mutations, now)?;
    let mut connection = acquire(database).await?;
    let mut tx = begin_memory_tx(&mut connection).await?;
    let ts = jiff_sqlx::ToSqlx::to_sqlx(now);
    if !inserts.ids.is_empty()
        && let Err(err) = execute_inserts(&mut tx, scope, &inserts, ts).await
    {
        if afd_db::constraint::violates_foreign_key(&err, FK_ENTRIES_FLEET_WORKSPACE) {
            tracing::debug!(event = "memory_ingest_fleet_deleted");
            return Ok(());
        }
        return Err(db_err(err));
    }
    if !updates.ids.is_empty() {
        execute_updates(&mut tx, scope, &updates, ts)
            .await
            .map_err(db_err)?;
    }
    if !deletes.is_empty() {
        sqlx::query(DELETE_FACT)
            .bind(&deletes)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

fn partition_mutations(
    entropy: &Entropy,
    mutations: Vec<PreparedMutation>,
    now: Timestamp,
) -> Result<(InsertBatch, UpdateBatch, Vec<Uuid7>), BackendError> {
    let mut inserts = InsertBatch::default();
    let mut updates = UpdateBatch::default();
    let mut deletes = Vec::new();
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
                inserts.push(id, content, shared, embedding);
            }
            PreparedMutation::Update {
                id,
                content,
                embedding,
                shared,
            } => updates.push(id, content, shared, embedding),
            PreparedMutation::Delete { id } => deletes.push(id),
        }
    }
    Ok((inserts, updates, deletes))
}

async fn execute_inserts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &MemoryScope,
    inserts: &InsertBatch,
    ts: jiff_sqlx::Timestamp,
) -> Result<(), sqlx::Error> {
    sqlx::query(INSERT_FACT)
        .bind(&inserts.ids)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(&inserts.keys)
        .bind(&inserts.contents)
        .bind(SEMANTIC_CATEGORY)
        .bind(&inserts.shared)
        .bind(&inserts.embeddings)
        .bind(&inserts.hashes)
        .bind(ts)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn execute_updates(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &MemoryScope,
    updates: &UpdateBatch,
    ts: jiff_sqlx::Timestamp,
) -> Result<(), sqlx::Error> {
    sqlx::query(UPDATE_FACT)
        .bind(&updates.ids)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(&updates.contents)
        .bind(&updates.shared)
        .bind(&updates.embeddings)
        .bind(&updates.hashes)
        .bind(ts)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(Default)]
struct InsertBatch {
    ids: Vec<Uuid7>,
    keys: Vec<String>,
    contents: Vec<String>,
    shared: Vec<bool>,
    embeddings: Vec<String>,
    hashes: Vec<String>,
}

impl InsertBatch {
    fn push(&mut self, id: Uuid7, content: String, shared: bool, embedding: String) {
        self.keys.push(format!("fact:{}", id.as_str()));
        self.hashes.push(content_hash(&content));
        self.ids.push(id);
        self.contents.push(content);
        self.shared.push(shared);
        self.embeddings.push(embedding);
    }
}

#[derive(Default)]
struct UpdateBatch {
    ids: Vec<Uuid7>,
    contents: Vec<String>,
    shared: Vec<bool>,
    embeddings: Vec<String>,
    hashes: Vec<String>,
}

impl UpdateBatch {
    fn push(&mut self, id: Uuid7, content: String, shared: bool, embedding: String) {
        self.hashes.push(content_hash(&content));
        self.ids.push(id);
        self.contents.push(content);
        self.shared.push(shared);
        self.embeddings.push(embedding);
    }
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
