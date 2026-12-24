//! Postgres-backed self-hosted user API keys (`identity.api_keys`).
//!
//! Used when `[identity] provider = "rauthy"` so `/v1/api-keys` and
//! `Authorization: Bearer ak_...` operate without Clerk's `/v1/api_keys` API.
//! Plaintext keys are drawn from [`Entropy`] via [`Minted::draw`] and revealed
//! once; Postgres stores only the lower-case hex SHA-256 digest.

use af_core::error_code::{self, Coded as _, Logged};
use af_core::id::Uuid7;
use af_core::paging::Page;
use af_crypto::entropy::Entropy;
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::credential::{CredentialKind, Presented};
use afd_auth::digest::Digest;
use afd_auth::minted::Minted;
use afd_auth::principal::Subject;
use afd_db::Db;
use afd_db::constraint::violates_unique;
use jiff::Timestamp;
use sqlx::FromRow;

use super::{ApiKeySort, KeyId, KeyRow, Listing, MintRequest, Revealed, Revoked};
use crate::sql::apikey as sql;
use crate::{Result, error};

/// Constraint guarding active API-key names per user.
const UQ_ACTIVE_NAME: &str = "uq_api_keys_user_id_name_active";

const CONTEXT_MINT: &str = "mint a self-hosted api key";
const CONTEXT_LIST: &str = "list self-hosted api keys";
const CONTEXT_REVOKE: &str = "revoke a self-hosted api key";
const CONTEXT_DELETE: &str = "delete a self-hosted api key";
const CONTEXT_LOOKUP: &str = "read a self-hosted api key";

/// Postgres-stored self-hosted API keys (`identity.api_keys`).
#[derive(Debug, Clone)]
pub struct PostgresApiKeys {
    database: Db,
    entropy: Entropy,
}

#[derive(Debug, FromRow)]
struct VerifyRow {
    id: Uuid7,
    name: String,
    oidc_subject: String,
    revoked_at: Option<jiff_sqlx::Timestamp>,
}

#[derive(Debug, FromRow)]
struct ListRow {
    id: Uuid7,
    name: String,
    created_at: jiff_sqlx::Timestamp,
    revoked_at: Option<jiff_sqlx::Timestamp>,
}

#[derive(Debug, FromRow)]
struct StatusRow {
    #[expect(dead_code, reason = "selected so the row decodes its key explicitly")]
    id: Uuid7,
    revoked_at: Option<jiff_sqlx::Timestamp>,
}

impl PostgresApiKeys {
    /// Binds the API-key store to Postgres and the host entropy source.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self { database, entropy }
    }

    /// Mints a new `ak_...` key for `request.subject`, storing only its SHA-256 digest.
    ///
    /// # Errors
    /// Returns `APIKEY_NAME_TAKEN` when an active key with the same name exists,
    /// `AUTH_FORBIDDEN` when the subject has no user row, or a datastore error.
    pub async fn mint(&self, request: &MintRequest<'_>, now: Timestamp) -> Result<Revealed> {
        let id = self.entropy.uuid7(now)?;
        let minted = Minted::draw(CredentialKind::TenantApiKey, &self.entropy)?;
        let mut conn = self.database.acquire().await?;
        let created: Option<(jiff_sqlx::Timestamp,)> = sqlx::query_as(sql::INSERT)
            .bind(&id)
            .bind(request.subject.as_str())
            .bind(request.name.as_str())
            .bind(minted.digest().as_str())
            .fetch_optional(&mut *conn)
            .await
            .map_err(|err| {
                if violates_unique(&err, UQ_ACTIVE_NAME) {
                    error::apikey_name_taken()
                } else {
                    error::query(CONTEXT_MINT)(err)
                }
            })?;
        let Some((created_at,)) = created else {
            return Err(error::unknown_subject());
        };
        Ok(Revealed {
            id: id.as_str().to_owned(),
            name: request.name.as_str().to_owned(),
            credential: minted.into_token(),
            created_at: created_at.to_jiff(),
        })
    }

    /// Lists all keys owned by `subject`, sorted and paginated by `page`.
    ///
    /// # Errors
    /// Returns a datastore error or `INVALID_REQUEST` on a malformed cursor.
    pub async fn list(&self, subject: &Subject, page: &Page<ApiKeySort>) -> Result<Listing> {
        let mut conn = self.database.acquire().await?;
        let rows: Vec<ListRow> = sqlx::query_as(sql::LIST_BY_SUBJECT)
            .bind(subject.as_str())
            .fetch_all(&mut *conn)
            .await
            .map_err(error::query(CONTEXT_LIST))?;
        let mapped = rows
            .into_iter()
            .map(|row| KeyRow {
                id: row.id.as_str().to_owned(),
                name: row.name,
                created_at: row.created_at.to_jiff(),
                revoked_at: row.revoked_at.map(jiff_sqlx::Timestamp::to_jiff),
            })
            .collect();
        Listing::paginate(mapped, page)
    }

    /// Revokes an active key owned by `subject`.
    ///
    /// # Errors
    /// Returns `APIKEY_NOT_FOUND` when absent or owned by another user,
    /// `APIKEY_ALREADY_REVOKED` when already revoked, or a datastore error.
    pub async fn revoke(&self, subject: &Subject, key: KeyId<'_>) -> Result<Revoked> {
        let Ok(key_id) = Uuid7::parse(key.as_str()) else {
            return Err(error::apikey_not_found());
        };
        let mut conn = self.database.acquire().await?;
        let updated: Option<(Option<jiff_sqlx::Timestamp>,)> = sqlx::query_as(sql::REVOKE)
            .bind(&key_id)
            .bind(subject.as_str())
            .fetch_optional(&mut *conn)
            .await
            .map_err(error::query(CONTEXT_REVOKE))?;
        if let Some((Some(revoked_at),)) = updated {
            return Ok(Revoked {
                id: key_id.as_str().to_owned(),
                revoked_at: revoked_at.to_jiff(),
            });
        }
        let existing: Option<StatusRow> = sqlx::query_as(sql::SELECT_FOR_SUBJECT)
            .bind(&key_id)
            .bind(subject.as_str())
            .fetch_optional(&mut *conn)
            .await
            .map_err(error::query(CONTEXT_LOOKUP))?;
        match existing {
            Some(row) if row.revoked_at.is_some() => Err(error::apikey_already_revoked()),
            _ => Err(error::apikey_not_found()),
        }
    }

    /// Permanently deletes an already-revoked key owned by `subject`.
    ///
    /// # Errors
    /// Returns `APIKEY_NOT_FOUND` when absent, `APIKEY_MUST_REVOKE_FIRST` when
    /// still active, or a datastore error.
    pub async fn delete(&self, subject: &Subject, key: KeyId<'_>) -> Result<()> {
        let Ok(key_id) = Uuid7::parse(key.as_str()) else {
            return Err(error::apikey_not_found());
        };
        let mut conn = self.database.acquire().await?;
        let deleted = sqlx::query(sql::DELETE)
            .bind(&key_id)
            .bind(subject.as_str())
            .execute(&mut *conn)
            .await
            .map_err(error::query(CONTEXT_DELETE))?;
        if deleted.rows_affected() > 0 {
            return Ok(());
        }
        let existing: Option<StatusRow> = sqlx::query_as(sql::SELECT_FOR_SUBJECT)
            .bind(&key_id)
            .bind(subject.as_str())
            .fetch_optional(&mut *conn)
            .await
            .map_err(error::query(CONTEXT_LOOKUP))?;
        match existing {
            Some(row) if row.revoked_at.is_none() => Err(error::apikey_must_revoke_first()),
            _ => Err(error::apikey_not_found()),
        }
    }
}

impl ApiKeyVerifier for PostgresApiKeys {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        let digest = Digest::of(presented);
        let mut conn = self
            .database
            .acquire()
            .await
            .inspect_err(|failure| {
                let error_code = error_code::INTERNAL_DB_UNAVAILABLE.as_str();
                let Logged {
                    error_code: cause_error_code,
                    reason,
                } = failure.logged();
                tracing::warn!(
                    error_code,
                    cause_error_code,
                    reason,
                    event = "postgres_api_key_verify_unavailable"
                );
            })
            .map_err(|_logged| ApiKeyVerifyError::Unavailable)?;
        let row: Option<VerifyRow> = sqlx::query_as(sql::SELECT_BY_HASH)
            .bind(digest.as_str())
            .fetch_optional(&mut *conn)
            .await
            .inspect_err(|failure| {
                let error_code = error_code::INTERNAL_DB_QUERY.as_str();
                let reason = failure.to_string();
                tracing::warn!(error_code, reason, event = "postgres_api_key_verify_failed");
            })
            .map_err(|_logged| ApiKeyVerifyError::Unavailable)?;
        let Some(row) = row else {
            return Err(ApiKeyVerifyError::Invalid);
        };
        if row.revoked_at.is_some() {
            return Err(ApiKeyVerifyError::Revoked);
        }
        let subject =
            Subject::new(&row.oidc_subject).map_err(|_blank| ApiKeyVerifyError::Invalid)?;
        Ok(VerifiedApiKey {
            id: row.id.as_str().into(),
            subject,
            name: row.name.into_boxed_str(),
        })
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test fixture values are static and valid"
)]
mod tests {
    use af_crypto::entropy::Entropy;
    use afd_auth::api_key::{ApiKeyVerifier as _, ApiKeyVerifyError};
    use afd_auth::credential::Presented;

    use super::PostgresApiKeys;

    #[tokio::test]
    async fn verify_api_key_reports_unavailable_when_pool_cannot_connect() {
        let keys = PostgresApiKeys::new(afd_db::test_util::unreachable_db(), Entropy::new());
        let presented = Presented::new("ak_unreachable_probe").expect("valid presented");
        assert_eq!(
            keys.verify_api_key(&presented).await,
            Err(ApiKeyVerifyError::Unavailable)
        );
    }
}
