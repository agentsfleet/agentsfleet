//! Runner-token and user-subject directory over the API Postgres pool.
//!
//! `Ok(None)` and `Err(Unavailable)` never collapse: a digest or subject that
//! matches nothing is an authentication rejection, whereas a Postgres blip is
//! `Unavailable` (503) so runners do not count outages toward self-termination.

mod rows;

use af_core::error_code::{self, Coded as _, Logged};
use af_core::id::Uuid7;
use afd_auth::account::AccountResolver;
use afd_auth::digest::Digest;
use afd_auth::principal::Subject;
use afd_auth::runner::{RunnerLookup, RunnerRecord};
use afd_db::Db;
use sqlx::FromRow;
use sqlx::postgres::PgRow;

use self::rows::{RunnerTokenRow, UserTenantRow};
use crate::error::{Result, Unavailable};
use crate::sql;

/// Resolves runner token digests and provider subjects against Postgres.
#[derive(Debug, Clone)]
pub struct Credentials {
    database: Db,
}

impl Credentials {
    /// A directory reading through `database`.
    #[must_use]
    pub const fn new(database: Db) -> Self {
        Self { database }
    }

    /// Runs `statement` bound to `key`, mapping every datastore error to
    /// [`Unavailable`] while preserving an unmatched row as `Ok(None)`.
    async fn fetch<R>(
        &self,
        class: &'static str,
        statement: &'static str,
        key: &str,
    ) -> Result<Option<R>>
    where
        R: for<'r> FromRow<'r, PgRow> + Send + Unpin,
    {
        let mut connection = self
            .database
            .acquire()
            .await
            .inspect_err(|failure| {
                let error_code = error_code::INTERNAL_DB_UNAVAILABLE.as_str();
                let Logged {
                    error_code: cause_error_code,
                    reason,
                } = failure.logged();
                let (event, message) = (
                    "credential_lookup_unavailable",
                    format_args!(
                        "no connection for a credential lookup — answering unavailable, \
                         never unknown, so a caller is not told its credential is bad"
                    ),
                );
                tracing::warn!(message, error_code, cause_error_code, class, reason, event);
            })
            .map_err(|_logged| Unavailable)?;

        sqlx::query_as::<_, R>(statement)
            .bind(key)
            .fetch_optional(&mut *connection)
            .await
            .inspect_err(|failure| {
                let error_code = error_code::INTERNAL_DB_QUERY.as_str();
                let reason = failure.to_string();
                let (event, message) = (
                    "credential_lookup_failed",
                    format_args!("credential lookup failed"),
                );
                tracing::warn!(message, error_code, class, reason, event);
            })
            .map_err(|_logged| Unavailable)
    }
}

impl RunnerLookup for Credentials {
    async fn resolve_runner(&self, digest: &Digest) -> Result<Option<RunnerRecord>> {
        Ok(self
            .fetch::<RunnerTokenRow>("runner_token", sql::SELECT_RUNNER_TOKEN, digest.as_str())
            .await?
            .map(RunnerTokenRow::into_record))
    }
}

impl AccountResolver for Credentials {
    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>> {
        Ok(self
            .fetch::<UserTenantRow>(
                "user_subject",
                sql::SELECT_USER_TENANT_BY_SUBJECT,
                subject.as_str(),
            )
            .await?
            .map(|row| row.home_tenant_id))
    }
}

#[cfg(test)]
mod tests;
