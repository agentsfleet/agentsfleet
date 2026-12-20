//! Atomic host sign-in replacement: conditional delete of the prior holder,
//! MCP pointer and revoked-grant migration, and insertion of the replacement
//! in one transaction.

use af_core::id::Uuid7;
use jiff::Timestamp;

use crate::error::{Result, query};
use crate::projection::Kind;
use crate::secret::{SecretBody, SecretName};
use crate::{Vault, sql};

const CONTEXT_REPLACE_HOST: &str = "replace a host sign-in secret";
const GRANT_TYPE_SECRET: &str = "secret";
const GRANT_STATUS_REVOKED: &str = "revoked";

/// What [`Vault::create_replacing`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceHost {
    /// Deleted `replaces`, migrated MCP pointers and revokes, and inserted `name`.
    Replaced,
    /// `replaces` was not a `custom_secret` currently holding `body`'s host.
    NotHeld,
}

impl Vault {
    /// Atomically deletes `replaces` (requiring `meta_kind = custom_secret` and
    /// `meta_host = body.host()`), repoints MCP servers and carries over revoked
    /// fleet grants from `replaces` to `name`, and inserts `body` under `name`
    /// in one transaction.
    ///
    /// # Errors
    /// Reports `NameTaken`, `HostTaken`, `StillReferenced`, or datastore/sealing errors.
    pub async fn create_replacing(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        body: &SecretBody,
        replaces: &SecretName,
        host: &str,
        now: Timestamp,
    ) -> Result<ReplaceHost> {
        if body.kind() != Kind::CustomSecret || body.host() != Some(host) {
            return Err(crate::error::ErrorKind::KindMismatch.into());
        }
        let mut transaction = self.begin().await?;
        let removed = self
            .directory
            .delete_replacing_in(
                &mut transaction,
                workspace,
                replaces,
                Kind::CustomSecret,
                host,
            )
            .await?;
        if !removed {
            return Ok(ReplaceHost::NotHeld);
        }
        sqlx::query(sql::REPOINT_MCP_SECRET)
            .bind(workspace)
            .bind(replaces.as_str())
            .bind(name.as_str())
            .execute(&mut *transaction)
            .await
            .map_err(query(CONTEXT_REPLACE_HOST))?;
        sqlx::query(sql::CLEAR_SUPERSEDED_GRANTS)
            .bind(workspace)
            .bind(replaces.as_str())
            .bind(name.as_str())
            .bind(GRANT_TYPE_SECRET)
            .bind(GRANT_STATUS_REVOKED)
            .execute(&mut *transaction)
            .await
            .map_err(query(CONTEXT_REPLACE_HOST))?;
        sqlx::query(sql::CARRY_REVOKED_GRANTS)
            .bind(workspace)
            .bind(replaces.as_str())
            .bind(name.as_str())
            .bind(GRANT_TYPE_SECRET)
            .bind(GRANT_STATUS_REVOKED)
            .execute(&mut *transaction)
            .await
            .map_err(query(CONTEXT_REPLACE_HOST))?;
        let fleets = self
            .create_in(&mut transaction, workspace, name, body, now)
            .await?;
        self.commit_activity(transaction, fleets)
            .await
            .map_err(query(CONTEXT_REPLACE_HOST))?;
        Ok(ReplaceHost::Replaced)
    }
}

#[cfg(test)]
#[path = "replace_host_tests.rs"]
mod tests;
