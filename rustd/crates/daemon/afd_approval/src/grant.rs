//! The operator's side of an integration grant: read the fleet's, take one back.
//!
//! # Why this is here and not in `afd_gate`
//!
//! `afd_gate`'s policy build reads the same table and asks a different
//! question: what this fleet's run may hold, once per run, and the only answer
//! it can act on is `approved` — absent, pending and revoked are one word to
//! it. A person browses every row a fleet holds, including the ones the run is
//! blind to, and answers them.
//!
//! That is the split [`crate::Inbox`] already makes over
//! `fleet.approval_gates`, and it is the same split for the same reason.
//! What the two sides share is one column's vocabulary, in
//! [`afd_api_wire::grant::status`], and nothing else — a second spelling of
//! `revoked` in either crate is a row one plane writes that the other stops
//! matching.
//!
//! This crate was already the grant table's writer before this module existed:
//! `sql::RESOLVE_GATE` moves the grant in the same statement that answers the
//! gate, because a crash between two statements would leave a gate saying yes
//! over a grant that never heard. The revoke below is the other direction of
//! that same authority.
//!
//! # Ownership is answered in SQL, twice, on purpose
//!
//! Whether the CALLER may act in the workspace is decided at the edge by a
//! layer. Whether the FLEET is in that workspace is decided here, because this
//! is the crate that can enforce it rather than trust it — and the revoke's own
//! statement re-answers it a second time in its join. See
//! [`grant_sql::REVOKE_GRANT`] for why the redundancy stays.

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_api_wire::grant::status;
use afd_db::Db;
use jiff::Timestamp;

use crate::grant_sql;
use crate::{Result, error};

/// Statement names, for the context a query failure carries.
const CONTEXT_SCOPE: &str = "grant.fleet.scope";
const CONTEXT_LIST: &str = "grant.list";
const CONTEXT_REVOKE: &str = "grant.revoke";

/// One grant as the operator's list shows it.
///
/// Owned rather than borrowed: the rows outlive the connection they were read
/// through, and the HTTP edge borrows FROM these when it renders the wire shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRow {
    /// The grant's own row id — what a revoke addresses it by.
    pub id: String,
    /// The vault key or integration the fleet asked for.
    pub service: String,
    /// The channel it reaches a run through, from [`afd_api_wire::grant::grant_type`].
    pub grant_type: String,
    /// Where the decision stands, from [`afd_api_wire::grant::status`].
    pub status: String,
    /// The approved GitHub scope, as stored JSON text.
    pub scope: Option<String>,
    /// A scope waiting on a person, as stored JSON text.
    pub requested_scope: Option<String>,
    /// When the grant was raised.
    pub created_at: Timestamp,
    /// When a person approved it, if one has.
    pub approved_at: Option<Timestamp>,
    /// When a person took that back, if one has.
    pub revoked_at: Option<Timestamp>,
    /// Why the row exists at all — `requested_reason` on the column.
    pub reason: String,
}

/// What a revoke did.
///
/// Three outcomes and not a `bool`, because two of them are refusals carrying
/// DIFFERENT registry codes and a caller cannot derive one from the other: a
/// fleet this workspace does not hold is not the same incident as a grant id
/// that names nothing, and an operator's remedy differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revocation {
    /// The grant was usable and now is not.
    Revoked,
    /// No such grant on that fleet, or it was already revoked.
    ///
    /// One arm for both, matching the sentence the caller is told: the grant is
    /// unusable either way, and telling them apart would only invite a retry.
    GrantAbsent,
    /// The workspace holds no fleet by that id.
    FleetAbsent,
}

/// A workspace's view of the grants its fleets hold.
///
/// Postgres and nothing else. The gate inbox beside it needs a queue as well —
/// an answered card resumes the run that asked — where a revoke continues
/// nothing: it withdraws a standing permission that the next run and the next
/// mint consult, so no run waits on it.
#[derive(Debug, Clone)]
pub struct IntegrationGrants {
    database: Db,
    entropy: Entropy,
}

impl IntegrationGrants {
    /// A grant surface over `database`, minting through `entropy`.
    ///
    /// The entropy source arrives for the same reason
    /// [`afd_gate`](https://docs.rs/afd_gate)'s gate store takes one: the
    /// request beside these two verbs mints the identifiers of the rows it
    /// writes, and it draws them through the workspace's one entropy surface
    /// rather than a second source with its own failure mode.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self { database, entropy }
    }

    /// The pool this surface reads and writes through.
    pub(crate) const fn database(&self) -> &Db {
        &self.database
    }

    /// The entropy source a requested row draws its identifiers from.
    pub(crate) const fn entropy(&self) -> &Entropy {
        &self.entropy
    }

    /// Every grant `fleet` holds, newest first.
    ///
    /// `Ok(None)` means `workspace` holds no fleet by that id — which covers a
    /// fleet that never existed and one that is another workspace's, because
    /// those must be one answer to a caller probing identifiers. It is
    /// deliberately NOT the same as an empty list: a fleet that never asked
    /// for access holds no grants and still exists.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn page(&self, workspace: &Uuid7, fleet: &Uuid7) -> Result<Option<Vec<GrantRow>>> {
        let mut connection = self.database.acquire().await?;
        let rows = sqlx::query_as::<_, StoredGrant>(grant_sql::SELECT_FLEET_GRANTS)
            .bind(fleet)
            .bind(workspace)
            .fetch_all(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_LIST))?;
        if rows.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            rows.into_iter()
                .filter_map(StoredGrant::into_grant)
                .collect(),
        ))
    }

    /// Takes one grant back.
    ///
    /// Idempotent in effect and honest in report: a second revoke changes no
    /// row — `status != 'revoked'` in the statement's predicate — and answers
    /// [`Revocation::GrantAbsent`], so a caller learns their request was
    /// already satisfied rather than being told it landed twice.
    ///
    /// The approval a revoked grant once had is left standing. `approved_at`
    /// is not cleared, so the row still records that a person said yes before
    /// somebody took it back — a history a cleared column would erase. The
    /// revoke is stamped on the database clock, as every write here is.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn revoke(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        grant: &Uuid7,
    ) -> Result<Revocation> {
        let mut connection = self.database.acquire().await?;
        if !holds(&mut connection, workspace, fleet).await? {
            return Ok(Revocation::FleetAbsent);
        }

        let revoked = sqlx::query(grant_sql::REVOKE_GRANT)
            .bind(status::REVOKED)
            .bind(grant)
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_REVOKE))?;

        Ok(revoked.map_or(Revocation::GrantAbsent, |_row| Revocation::Revoked))
    }
}

/// Whether `workspace` holds `fleet` at all.
///
/// Both verbs open with it, on the connection they already hold, because both
/// must tell "no such fleet here" from their own absent row — and the two
/// carry different registry codes at the edge. A free function rather than a
/// method: it needs the connection and the two identifiers, and nothing else
/// the store owns.
///
/// The predicate decides the authorization in the place that can enforce it,
/// rather than reading `fleet.fleets.workspace_id` back and comparing it here,
/// so no row comes back to be compared wrongly.
async fn holds(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<bool> {
    sqlx::query(grant_sql::SELECT_FLEET_IN_WORKSPACE)
        .bind(fleet)
        .bind(workspace)
        .fetch_optional(connection)
        .await
        .map(|row| row.is_some())
        .map_err(error::query(CONTEXT_SCOPE))
}

/// One grant row as [`grant_sql::SELECT_FLEET_GRANTS`] returns it, by column
/// name, so the projection and the decoder cannot drift by position.
///
/// The `LEFT JOIN` against `fleet.fleets` yields one row with NULL grant
/// columns when the fleet exists in the workspace but holds no grants.
#[derive(Debug, sqlx::FromRow)]
struct StoredGrant {
    id: Option<Uuid7>,
    service: Option<String>,
    grant_type: Option<String>,
    status: Option<String>,
    scope: Option<String>,
    requested_scope: Option<String>,
    created_at: Option<jiff_sqlx::Timestamp>,
    approved_at: Option<jiff_sqlx::Timestamp>,
    revoked_at: Option<jiff_sqlx::Timestamp>,
    reason: Option<String>,
}

impl StoredGrant {
    fn into_grant(self) -> Option<GrantRow> {
        Some(GrantRow {
            id: self.id?.into(),
            service: self.service?,
            grant_type: self.grant_type?,
            status: self.status?,
            scope: self.scope,
            requested_scope: self.requested_scope,
            created_at: self.created_at?.to_jiff(),
            approved_at: self.approved_at.map(jiff_sqlx::Timestamp::to_jiff),
            revoked_at: self.revoked_at.map(jiff_sqlx::Timestamp::to_jiff),
            reason: self.reason?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Revocation;

    #[test]
    fn a_revoke_reports_three_outcomes_that_no_two_of_which_collapse() {
        // The variants exist to carry two DIFFERENT registry codes out of one
        // verb, so an equality that held between any pair would be the bug:
        // the edge would answer one code where the store meant the other.
        assert_ne!(Revocation::Revoked, Revocation::GrantAbsent);
        assert_ne!(Revocation::Revoked, Revocation::FleetAbsent);
        assert_ne!(Revocation::GrantAbsent, Revocation::FleetAbsent);
    }
}
