//! host-connection heartbeat confirmation, extension, and active-attempt cancellation lookup.

use af_core::id::Uuid7;
use jiff::Timestamp;
use sqlx::PgConnection;

use super::{Authority, Checked, Confirmed, Decision, Prepared, Refusal, sql};
use crate::{Result, Runners, error::query};

#[derive(sqlx::FromRow)]
struct AcquiredRow {
    credential_matches: bool,
    active: bool,
    status: String,
    owned: bool,
    run_version: Option<i64>,
    heartbeat_expires_at: Option<jiff_sqlx::Timestamp>,
    superseded_connections: Vec<Uuid7>,
}

impl Runners {
    /// Commit a prepared host connection, returning its initial heartbeat deadline and any
    /// superseded connections closed by a clean restart.
    ///
    /// # Errors
    /// Preserves database failures; durable refusals remain classified decisions.
    pub async fn confirm_heartbeat(&self, prepared: Prepared) -> Result<Decision<Confirmed>> {
        let row = sqlx::query_as::<_, AcquiredRow>(sql::ACQUIRE)
            .bind(&prepared.runner)
            .bind(prepared.digest.as_str())
            .bind(&prepared.connection)
            .bind(crate::sql::RUNNER_STATUS_ACTIVE)
            .bind(prepared.previous.as_ref())
            .bind(prepared.reused)
            .bind(self.clock().ttl())
            .fetch_optional(&mut *self.pool().acquire().await?)
            .await
            .map_err(query(sql::CONTEXT))?;
        Ok(match row {
            None => Decision::Refused(Refusal::Credential),
            Some(row) => {
                let checked = Checked {
                    credential_matches: row.credential_matches,
                    active: row.active,
                    status: row.status,
                    owned: row.owned,
                };
                match checked.decision() {
                    Decision::Allowed(()) => {
                        let (Some(heartbeat_expires_at), Some(run_version)) = (
                            row.heartbeat_expires_at.map(jiff_sqlx::Timestamp::to_jiff),
                            row.run_version,
                        ) else {
                            return Ok(Decision::Refused(Refusal::Superseded));
                        };
                        Decision::Allowed(Confirmed {
                            authority: Authority {
                                run_version,
                                runner: prepared.runner,
                                connection: prepared.connection,
                                digest: prepared.digest,
                            },
                            heartbeat_expires_at,
                            reused: prepared.reused,
                            superseded_connections: row.superseded_connections,
                        })
                    }
                    Decision::Refused(refusal) => Decision::Refused(refusal),
                }
            }
        })
    }

    /// Extends one active host connection's `heartbeat_expires_at` in place without mutating
    /// attempt or lane rows. Returns `None` if the connection was closed or superseded.
    ///
    /// # Errors
    /// Propagates database failures.
    pub(crate) async fn extend_connection_heartbeat(
        &self,
        connection: &mut PgConnection,
        authority: &Authority,
    ) -> Result<Option<Timestamp>> {
        let expiry: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(sql::EXTEND_HEARTBEAT)
            .bind(authority.connection())
            .bind(authority.runner())
            .bind(self.clock().ttl())
            .bind(authority.digest().as_str())
            .bind(crate::sql::RUNNER_STATUS_ACTIVE)
            .fetch_optional(connection)
            .await
            .map_err(query(sql::CONTEXT))?;
        Ok(expiry.map(jiff_sqlx::Timestamp::to_jiff))
    }

    /// Returns any attempt identifiers reported by a host heartbeat that are cancelled,
    /// superseded, or missing.
    ///
    /// # Errors
    /// Propagates database failures.
    pub(crate) async fn cancelled_attempts(
        &self,
        connection: &mut PgConnection,
        runner: &Uuid7,
        active_attempts: &[Uuid7],
    ) -> Result<Vec<Uuid7>> {
        if active_attempts.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<Uuid7> = sqlx::query_scalar(sql::SELECT_CANCELLED_ATTEMPTS)
            .bind(active_attempts)
            .bind(runner)
            .bind(crate::sql::RUN_STATUS_ACTIVE)
            .fetch_all(connection)
            .await
            .map_err(query(sql::CONTEXT))?;
        Ok(ids)
    }
}
