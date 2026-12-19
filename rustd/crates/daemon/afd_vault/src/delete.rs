//! Removing a credential, guarded by `model.tenant_models`'s `fk_tenant_models_secret`
//! foreign key.
//!
//! `model.tenant_models (secret_id, workspace_id)` references `vault.secrets (id, workspace_id)`
//! with `NO ACTION`. Deleting an unreferenced credential takes one statement (1 RT); deleting one
//! still named by any model registry entry raises SQLSTATE `23503` on `fk_tenant_models_secret`
//! in that same single statement, and Postgres enforces lock order without a manual multi-statement
//! lock protocol.

use af_core::id::Uuid7;
use afd_db::constraint::violates_foreign_key;
use sqlx::{PgExecutor, Transaction};

use crate::error::{Result, query, still_referenced};
use crate::secret::SecretName;
use crate::{Directory, sql};

/// The context a failed delete reports under.
const CONTEXT_DELETE: &str = "delete a workspace secret";

/// The composite foreign key on `model.tenant_models` that guards secret deletion.
const FK_TENANT_MODELS_SECRET: &str = "fk_tenant_models_secret";

/// What a delete found.
///
/// A value rather than a `bool`, because a caller reading `Ok(false)` at the
/// HTTP edge has to remember which way round it is — and both outcomes answer
/// 204, so nothing forces them to get it right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    /// The row was there and is now gone.
    Removed,
    /// Nothing was held under that name. The request got what it wanted.
    AlreadyAbsent,
}

impl Directory {
    /// Removes the credential at `(workspace, name)` in one statement if no model
    /// registry entry references it.
    ///
    /// Idempotent: a name this workspace does not hold answers
    /// [`Deleted::AlreadyAbsent`] rather than failing, and so does one a
    /// concurrent delete removed first. Both mean the same thing to the caller —
    /// the credential is not there — and the route answers 204 for either.
    ///
    /// # Errors
    /// Refuses a credential that `model.tenant_models` still references (`23503` on
    /// `fk_tenant_models_secret`), and reports a datastore that would not answer.
    pub async fn delete(&self, workspace: &Uuid7, name: &SecretName) -> Result<Deleted> {
        let mut connection = self.database.acquire().await?;
        let deleted = execute_delete(&mut *connection, workspace, name).await?;
        if deleted == Deleted::Removed {
            let workspace_id = workspace.as_str();
            let secret_name = name.as_str();
            tracing::debug!(
                workspace = workspace_id,
                name = secret_name,
                event = "secret_deleted_workspace"
            );
            {
                let (name, event) = (&secret_name, &"secret_deleted");
                tracing::info!(name, event);
            };
        }
        Ok(deleted)
    }

    /// [`Self::delete`] inside the caller's transaction.
    ///
    /// # Errors
    /// As [`Self::delete`]. The transaction is the caller's to commit; dropping
    /// it rolls back, which is the property this seam is for.
    pub async fn delete_in(
        &self,
        transaction: &mut Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        name: &SecretName,
    ) -> Result<Deleted> {
        execute_delete(&mut **transaction, workspace, name).await
    }

    /// Conditionally deletes `old_name` inside `transaction` ONLY when it is
    /// still a `custom_secret` holding canonical `expected_host`.
    ///
    /// Returns `Ok(true)` iff exactly one row was deleted, so two concurrent
    /// replacers serialize on the row lock and the second finds zero rows.
    ///
    /// # Errors
    /// Reports `StillReferenced` on `fk_tenant_models_secret` or datastore errors.
    pub async fn delete_replacing_in(
        &self,
        transaction: &mut Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        old_name: &SecretName,
        expected_kind: crate::Kind,
        expected_host: &str,
    ) -> Result<bool> {
        let outcome = sqlx::query(sql::DELETE_SECRET_IF_HELD)
            .bind(workspace)
            .bind(old_name.as_str())
            .bind(expected_kind.as_str())
            .bind(expected_host)
            .execute(&mut **transaction)
            .await;
        match outcome {
            Ok(done) => Ok(done.rows_affected() == 1),
            Err(err) if violates_foreign_key(&err, FK_TENANT_MODELS_SECRET) => {
                Err(still_referenced())
            }
            Err(err) => Err(query(CONTEXT_DELETE)(err)),
        }
    }
}

async fn execute_delete<'e>(
    executor: impl PgExecutor<'e>,
    workspace: &Uuid7,
    name: &SecretName,
) -> Result<Deleted> {
    let outcome = sqlx::query(sql::DELETE_SECRET)
        .bind(workspace)
        .bind(name.as_str())
        .execute(executor)
        .await;
    match outcome {
        Ok(done) if done.rows_affected() > 0 => Ok(Deleted::Removed),
        Ok(_) => Ok(Deleted::AlreadyAbsent),
        Err(err) if violates_foreign_key(&err, FK_TENANT_MODELS_SECRET) => Err(still_referenced()),
        Err(err) => Err(query(CONTEXT_DELETE)(err)),
    }
}
