//! Batched `ADD`/`UPDATE`/`DELETE` mutations on `memory.entries` under `memory_runtime`.

use af_core::etag::sha256_hex;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;
use sqlx::{Acquire as _, PgConnection};

use super::store::{PreparedMutation, acquire, db_err};
use crate::backend::{BackendError, IngestClaim, MemoryScope};
use crate::window::SEMANTIC_CATEGORY;

const INSERT_FACT: &str = include_str!("sql/insert_fact.sql");
const UPDATE_FACT: &str = include_str!("sql/update_fact.sql");
const DELETE_FACT: &str = include_str!("sql/delete_fact.sql");

/// Commits all reconciled `ADD`/`UPDATE`/`DELETE` mutations in one transaction
/// with one batch per operation kind. Queued turns must still own their claim.
///
/// Each fact is dated `settled_at`, when its turn settled, and none that a later
/// turn has written since is changed. Earlier turns still to be saved are told
/// what was deleted.
pub(super) async fn apply_mutations(
    database: &Db,
    entropy: &Entropy,
    scope: &MemoryScope,
    mutations: Vec<PreparedMutation>,
    settled_at: Timestamp,
    claim: Option<&IngestClaim>,
) -> Result<(), BackendError> {
    if mutations.is_empty() {
        return Ok(());
    }
    let (inserts, updates, deletes) = batches(entropy, mutations, settled_at)?;
    let mut connection = acquire(database).await?;
    let Some(mut tx) = begin_locked_memory_tx(&mut connection, scope).await? else {
        return Ok(());
    };
    let ts = jiff_sqlx::ToSqlx::to_sqlx(settled_at);
    if !inserts.ids.is_empty() {
        inserts.insert(&mut tx, scope, ts).await.map_err(db_err)?;
    }
    if !updates.ids.is_empty() {
        updates.update(&mut tx, scope, ts).await?;
    }
    if !deletes.is_empty() {
        delete_facts(&mut tx, scope, &deletes, settled_at).await?;
    }
    // Lock entries before jobs, just as forget does. A stale reply must roll
    // back the entire batch, including fresh keys, before any reader sees it.
    // The worker then releases the moved claim through complete.sql.
    if let Some(claim) = claim
        && sqlx::query(crate::ingest::sql::LOCK_CLAIM)
            .bind(&claim.job_id)
            .bind(jiff_sqlx::ToSqlx::to_sqlx(claim.claimed_at))
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .is_none()
    {
        tracing::debug!(event = "memory_ingest_claim_superseded");
        return tx.rollback().await.map_err(db_err);
    }
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

async fn begin_locked_memory_tx<'c>(
    connection: &'c mut sqlx::pool::PoolConnection<sqlx::Postgres>,
    scope: &MemoryScope,
) -> Result<Option<sqlx::Transaction<'c, sqlx::Postgres>>, BackendError> {
    let mut tx = connection.begin().await.map_err(db_err)?;
    let exists: Option<i32> = sqlx::query_scalar(crate::sql::LOCK_FLEET_KEY_SHARE)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
    if exists.is_none() {
        let fleet_id = scope.fleet_id.as_str();
        let event = "memory_ingest_fleet_deleted";
        tracing::debug!(fleet_id, event);
        tx.commit().await.map_err(db_err)?;
        return Ok(None);
    }
    sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    Ok(Some(tx))
}

fn batches(
    entropy: &Entropy,
    mutations: Vec<PreparedMutation>,
    settled_at: Timestamp,
) -> Result<(FactBatch, FactBatch, Vec<Uuid7>), BackendError> {
    let (mut inserts, mut updates, mut deletes) =
        (FactBatch::default(), FactBatch::default(), Vec::new());
    for mutation in mutations {
        match mutation {
            PreparedMutation::Insert {
                content,
                embedding,
                shared,
            } => {
                let id = entropy
                    .uuid7(settled_at)
                    .map_err(|err| BackendError::Unavailable(err.to_string()))?;
                inserts.push(id, true, content, shared, embedding);
            }
            PreparedMutation::Update {
                id,
                content,
                embedding,
                shared,
            } => updates.push(id, false, content, shared, embedding),
            PreparedMutation::Delete { id } => deletes.push(id),
        }
    }
    Ok((inserts, updates, deletes))
}

/// Deletes the facts `ids`, and tells the earlier turns still to be saved what
/// they said.
async fn delete_facts(
    connection: &mut PgConnection,
    scope: &MemoryScope,
    ids: &[Uuid7],
    settled_at: Timestamp,
) -> Result<(), BackendError> {
    let forgotten: Vec<String> = sqlx::query_scalar(DELETE_FACT)
        .bind(ids)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(settled_at))
        .fetch_all(&mut *connection)
        .await
        .map_err(db_err)?;
    if forgotten.is_empty() {
        return Ok(());
    }
    let whose = (&scope.workspace_id, &scope.fleet_id);
    crate::ingest::tell_forgotten(connection, whose, &forgotten, settled_at)
        .await
        .map_err(db_err)
}

#[derive(Default)]
struct FactBatch {
    ids: Vec<Uuid7>,
    keys: Vec<String>,
    contents: Vec<String>,
    shared: Vec<bool>,
    embeddings: Vec<String>,
    hashes: Vec<String>,
}

impl FactBatch {
    fn push(
        &mut self,
        id: Uuid7,
        with_key: bool,
        content: String,
        shared: bool,
        embedding: String,
    ) {
        if with_key {
            self.keys.push(format!("fact:{}", id.as_str()));
        }
        self.hashes.push(sha256_hex(content.trim().as_bytes()));
        self.ids.push(id);
        self.contents.push(content);
        self.shared.push(shared);
        self.embeddings.push(embedding);
    }

    async fn insert(
        &self,
        connection: &mut PgConnection,
        scope: &MemoryScope,
        ts: jiff_sqlx::Timestamp,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(INSERT_FACT)
            .bind(&self.ids)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .bind(&self.keys)
            .bind(&self.contents)
            .bind(SEMANTIC_CATEGORY)
            .bind(&self.shared)
            .bind(&self.embeddings)
            .bind(&self.hashes)
            .bind(ts)
            .execute(connection)
            .await?;
        Ok(())
    }

    async fn update(
        &self,
        connection: &mut PgConnection,
        scope: &MemoryScope,
        ts: jiff_sqlx::Timestamp,
    ) -> Result<(), BackendError> {
        sqlx::query(UPDATE_FACT)
            .bind(&self.ids)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .bind(&self.contents)
            .bind(&self.shared)
            .bind(&self.embeddings)
            .bind(&self.hashes)
            .bind(ts)
            .execute(connection)
            .await
            .map_err(db_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "unit tests fail loudly on unmet preconditions"
    )]

    use super::*;

    #[test]
    fn batches_reports_unavailable_when_entropy_fails() {
        let (entropy, ctrl) = Entropy::new_mocked();
        ctrl.fail_next();
        let err = batches(
            &entropy,
            vec![PreparedMutation::Insert {
                content: "fact".into(),
                embedding: "[0]".into(),
                shared: false,
            }],
            Timestamp::UNIX_EPOCH,
        )
        .err()
        .expect("entropy failure must surface as BackendError::Unavailable");
        assert!(matches!(err, BackendError::Unavailable(_)));
    }
}
