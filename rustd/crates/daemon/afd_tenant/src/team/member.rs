//! Listing an account's members, and removing one without leaving it ownerless.

use af_core::id::Uuid7;
use jiff::Timestamp;

use super::{Member, Removal, Team};
use crate::sql::member as sql;
use crate::workspace::access::{ROLE_MEMBER, ROLE_OWNER, Role};
use crate::{Result, error};

/// The context each statement failure here reports under.
const CONTEXT_LIST: &str = "list members";
const CONTEXT_REMOVE: &str = "remove member";

impl Team {
    /// The account's members, oldest membership first.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a stored role this
    /// build cannot read.
    pub async fn members(&self, tenant: &Uuid7) -> Result<Vec<Member>> {
        let mut connection = self.database.acquire().await?;
        let rows: Vec<MemberRow> = sqlx::query_as(sql::SELECT_MEMBERS)
            .bind(tenant)
            .fetch_all(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_LIST))?;
        rows.into_iter().map(MemberRow::parse).collect()
    }

    /// Removes `user`'s membership in the account.
    ///
    /// Nothing is locked; see [`sql::DELETE_MEMBERSHIP`] for the race that
    /// leaves open. Removing a membership that does not exist is
    /// [`Removal::Absent`], not an error.
    ///
    /// # Errors
    /// Refuses removing the account's last owner; reports a datastore that
    /// would not answer.
    pub async fn remove(&self, tenant: &Uuid7, user: &Uuid7) -> Result<Removal> {
        let raise = error::query(CONTEXT_REMOVE);
        let mut connection = self.database.acquire().await?;
        let row: Option<RemovalRow> = sqlx::query_as(sql::DELETE_MEMBERSHIP)
            .bind(tenant)
            .bind(user)
            .bind(ROLE_OWNER)
            .bind(ROLE_MEMBER)
            .fetch_optional(connection.as_mut())
            .await
            .map_err(&raise)?;
        let Some(row) = row else {
            return Ok(Removal::Absent);
        };
        let _role = Role::parse(&row.role)?;
        if !row.deleted {
            return Err(error::member_last_owner());
        }

        let tenant_id = tenant.as_str();
        let user_id = user.as_str();
        tracing::debug!(tenant_id, user_id, event = "workspace_member_removed_ids");
        tracing::info!(event = "workspace_member_removed");
        Ok(Removal::Removed)
    }
}

/// What [`sql::DELETE_MEMBERSHIP`] reports for an existing member.
#[derive(Debug, sqlx::FromRow)]
struct RemovalRow {
    role: String,
    deleted: bool,
}

/// One member's row, by column name.
#[derive(Debug, sqlx::FromRow)]
struct MemberRow {
    user_id: Uuid7,
    display_name: Option<String>,
    email: String,
    oidc_subject: String,
    role: String,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    joined_at: Timestamp,
}

impl MemberRow {
    /// The member this row stores. The user identifier and the role each
    /// parse, and a role this build does not know surfaces as its own error.
    fn parse(self) -> Result<Member> {
        let role = Role::parse(&self.role)?;
        Ok(Member {
            user: self.user_id,
            display_name: self.display_name,
            email: self.email,
            subject: self.oidc_subject,
            role,
            joined_at: self.joined_at,
        })
    }
}
