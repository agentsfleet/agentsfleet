//! Stable channel ownership for deterministic notices; never a model execution target.
use super::ChannelId;
use crate::error::{self, COLUMN_FLEET, Result, row_unreadable, stored_status};
use crate::{Ingress, sql};
use af_core::id::Uuid7;
use afd_api_wire::access::namespace;
use afd_state::FleetStatus;
use jiff::Timestamp;

const CONTEXT_OWNER: &str = "resolve channel notice owner";
const CONTEXT_BIND: &str = "bind channel notice owner";

/// A channel's notice owner, as its binding reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeOwner {
    /// The notice owner fleet.
    pub fleet: Uuid7,
    /// The workspace that owns this fleet.
    pub workspace: Uuid7,
    /// Lifecycle status; an archived owner cannot acquire new notice deliveries.
    pub status: FleetStatus,
    /// Whether this fleet currently has an active restriction blocking `provider`.
    pub restricted: bool,
}

impl Ingress {
    /// The fleet bound as `channel`'s notice owner in `team` on `provider`, if one
    /// is bound in `workspace`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and a row this build cannot
    /// read.
    pub async fn notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
    ) -> Result<Option<NoticeOwner>> {
        let mut connection = self.database.acquire().await?;
        let found: Option<OwnerRow> = sqlx::query_as(sql::SELECT_NOTICE_OWNER)
            .bind(provider)
            .bind(team)
            .bind(channel.as_str())
            .bind(workspace)
            .bind(namespace::VAULT)
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_OWNER))?;
        found.map(OwnerRow::bound).transpose()
    }

    /// Binds `fleet` as `channel`'s notice owner unless `workspace` already has
    /// one bound, and answers whichever fleet is bound there. `now` mints the
    /// binding's id; Postgres stamps the row.
    ///
    /// # Errors
    /// Reports entropy or an instant that would not mint the binding's id, a
    /// datastore that would not answer, and a row this build cannot read.
    pub async fn bind_notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
        fleet: &Uuid7,
        now: Timestamp,
    ) -> Result<Uuid7> {
        let id = self.entropy.uuid7(now)?;
        let mut connection = self.database.acquire().await?;
        let bound: Option<Uuid7> = sqlx::query_scalar(sql::INSERT_NOTICE_OWNER)
            .bind(&id)
            .bind(provider)
            .bind(team)
            .bind(channel.as_str())
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_BIND))?;
        drop(connection);
        match bound {
            Some(bound) => Ok(bound),
            // The insert waited on a concurrent one and did nothing, and its
            // own read was taken before that commit; a fresh statement sees it.
            None => self
                .notice_owner(workspace, provider, team, channel)
                .await?
                .map(|bound| bound.fleet)
                .ok_or_else(|| row_unreadable(COLUMN_FLEET)),
        }
    }
}

#[derive(Debug, sqlx::FromRow)]
struct OwnerRow {
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    status: String,
    restricted: bool,
}
impl OwnerRow {
    fn bound(self) -> Result<NoticeOwner> {
        Ok(NoticeOwner {
            fleet: self.fleet_id.clone(),
            workspace: self.workspace_id.clone(),
            status: stored_status(&self.status)?,
            restricted: self.restricted,
        })
    }
}
