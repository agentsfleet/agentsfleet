//! Stable channel ownership for deterministic notices; never a model execution target.
use super::ChannelId;
use crate::error::{self, COLUMN_FLEET, Result, row_unreadable, stored_status};
use crate::{Ingress, sql};
use af_core::id::Uuid7;
use afd_state::FleetStatus;
use jiff::Timestamp;

const CONTEXT_OWNER: &str = "resolve channel notice owner";
const CONTEXT_BIND: &str = "bind channel notice owner";

/// A channel's notice owner, as its binding reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeOwner {
    /// The notice owner fleet.
    pub fleet: Uuid7,
    /// Lifecycle status; an archived owner cannot acquire new notice deliveries.
    pub status: FleetStatus,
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
        notice_owner_on(connection.as_mut(), workspace, provider, team, channel).await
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
        match bound {
            Some(bound) => Ok(bound),
            // The insert waited on a concurrent one and did nothing, and its
            // own read was taken before that commit; a fresh statement on the
            // same connection sees the committed winner.
            None => notice_owner_on(connection.as_mut(), workspace, provider, team, channel)
                .await?
                .map(|bound| bound.fleet)
                .ok_or_else(|| row_unreadable(COLUMN_FLEET)),
        }
    }
}

async fn notice_owner_on(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    provider: &str,
    team: &str,
    channel: &ChannelId,
) -> Result<Option<NoticeOwner>> {
    let found: Option<OwnerRow> = sqlx::query_as(sql::SELECT_NOTICE_OWNER)
        .bind(provider)
        .bind(team)
        .bind(channel.as_str())
        .bind(workspace)
        .fetch_optional(connection)
        .await
        .map_err(error::query(CONTEXT_OWNER))?;
    found.map(OwnerRow::bound).transpose()
}

#[derive(Debug, sqlx::FromRow)]
struct OwnerRow {
    fleet_id: Uuid7,
    status: String,
}
impl OwnerRow {
    fn bound(self) -> Result<NoticeOwner> {
        Ok(NoticeOwner {
            fleet: self.fleet_id.clone(),
            status: stored_status(&self.status)?,
        })
    }
}
