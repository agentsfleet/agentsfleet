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

/// Request identity supplied by the already-authenticated HTTP adapter.
#[derive(Debug, Clone, Copy)]
pub struct Access<'a> {
    /// Workspace in the route, already checked by ordinary ownership middleware.
    pub workspace: &'a Uuid7,
    /// Authenticated person; never accepted from a JSON body.
    pub subject: &'a str,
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

/// [`current`] for a read or an assignment, which holds nothing: the same
/// membership test, with no lock on the person.
pub(crate) async fn unlocked(connection: &mut PgConnection, access: Access<'_>) -> Result<Person> {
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
