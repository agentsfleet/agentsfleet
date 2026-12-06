//! Creator privacy is stronger than ordinary workspace and platform scopes:
//! every person-facing verb re-checks that its caller is still a member.

mod sql;

use crate::{
    Result,
    error::{ErrorKind, query},
};
use af_core::id::Uuid7;
use sqlx::PgConnection;

const CONTEXT: &str = "check current workspace membership";

/// Membership already proven by the workspace ownership layer for the current request.
#[derive(Debug, Clone, Copy)]
pub struct VerifiedMember<'a> {
    /// The caller's `identity.users.id`.
    pub user: &'a Uuid7,
    /// The workspace's owning tenant (`identity.workspaces.tenant_id`).
    pub tenant: &'a Uuid7,
}

/// Request identity supplied by the already-authenticated HTTP adapter.
#[derive(Debug, Clone, Copy)]
pub struct Access<'a> {
    /// Workspace in the route, already checked by ordinary ownership middleware.
    pub workspace: &'a Uuid7,
    /// Authenticated person; never accepted from a JSON body.
    pub subject: &'a str,
    /// Membership proven by the workspace ownership layer for this request, when
    /// it resolved a local `identity.users` row via `identity.memberships`.
    /// Read paths skip re-querying `identity.memberships` when this is `Some`.
    pub verified: Option<VerifiedMember<'a>>,
}

pub(crate) struct Person {
    pub(crate) id: Uuid7,
    pub(crate) owner: Uuid7,
}

/// [`sql::PERSON`]'s and [`sql::PERSON_READ`]'s row, by column name.
#[derive(sqlx::FromRow)]
struct PersonRow {
    user_id: Uuid7,
    owner_id: Uuid7,
}

/// The authenticated person, still a member, with their row key-shared until
/// the caller's write commits.
pub(crate) async fn current(connection: &mut PgConnection, access: Access<'_>) -> Result<Person> {
    person(connection, access, sql::PERSON).await
}

/// [`current`] for a read or an assignment, which holds nothing: reuses the
/// ownership layer's verified membership when present, or runs the unlocked
/// membership check when absent.
pub(crate) async fn unlocked(connection: &mut PgConnection, access: Access<'_>) -> Result<Person> {
    if let Some(verified) = access.verified {
        return Ok(Person {
            id: verified.user.clone(),
            owner: verified.tenant.clone(),
        });
    }
    person(connection, access, sql::PERSON_READ).await
}

async fn person(
    connection: &mut PgConnection,
    access: Access<'_>,
    statement: &'static str,
) -> Result<Person> {
    let row: PersonRow = sqlx::query_as(statement)
        .bind(access.workspace)
        .bind(access.subject)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(CONTEXT))?
        .ok_or(ErrorKind::Hidden)?;
    Ok(Person {
        id: row.user_id,
        owner: row.owner_id,
    })
}
