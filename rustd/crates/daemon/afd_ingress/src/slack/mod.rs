//! A chat mention's fleets: who in a workspace can answer a Slack mention or DM.
//!
//! Perplexity-style zero-friction routing: channel-pinned fleets answer when
//! configured, and unconfigured channels fall back to active workspace fleets
//! (excluding any fleet with an active `fleet.access_restrictions` row on
//! `slack`).

use af_core::id::Uuid7;
use af_wire::trigger_verb::TriggerKind;
use afd_api_wire::access::namespace;
use afd_state::FleetStatus;

use crate::error::{self, Result};
use crate::{Ingress, sql};

mod admit;
mod message;
mod notice;
mod notice_owner;
mod route;

pub use self::admit::MentionTurn;
pub use self::message::{Composed, THREAD_HEADING, THREAD_UNAVAILABLE, compose};
pub use self::notice::{NoticeOwed, notice_text};
pub use self::notice_owner::NoticeOwner;
pub use self::route::{Notice, Route, route};
/// The channel type used by mention routing and notice ownership.
pub(crate) use af_fleet_runtime::config::ChannelId;

/// Statement name, for the context a query failure carries.
const CONTEXT_MENTION_SUBSCRIBERS: &str = "resolve mention subscribers";

/// The statuses a subscriber can be read in.
///
/// Archived fleets are read, not skipped: a person who addresses one by name
/// is owed a notice saying so.
const READABLE: [FleetStatus; 2] = [FleetStatus::Active, FleetStatus::Archived];

/// Slack provider name checked against `fleet.access_restrictions`.
const SERVICE_SLACK: &str = "slack";

/// One fleet eligible to answer a Slack mention or DM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscriber {
    /// The fleet.
    pub fleet: Uuid7,
    /// The workspace that owns this fleet.
    pub workspace: Uuid7,
    /// The name a person addresses it by.
    pub name: String,
    /// Whether it can run now; an archived fleet earns a notice when named.
    pub runnable: bool,
}

impl Ingress {
    /// The fleets in `tenant` whose `mention` row pins them to `channel` on
    /// `provider`, in fleet-id order, excluding fleets restricted from `provider`.
    ///
    /// # Errors
    /// Reports a datastore failure or unreadable stored fleet status.
    pub async fn mention_subscribers(
        &self,
        tenant: &Uuid7,
        provider: &str,
        channel: &ChannelId,
    ) -> Result<Vec<Subscriber>> {
        let statuses: Vec<&str> = READABLE.iter().map(|status| status.as_str()).collect();
        let mut connection = self.database.acquire().await?;
        let rows: Vec<CandidateRow> = sqlx::query_as(sql::SELECT_MENTION_CANDIDATES)
            .bind(tenant)
            .bind(&statuses)
            .bind(TriggerKind::Mention.as_str())
            .bind(provider.to_ascii_lowercase())
            .bind(channel.as_str())
            .bind(namespace::VAULT)
            .fetch_all(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_MENTION_SUBSCRIBERS))?;
        drop(connection);

        rows.into_iter()
            .map(|row| subscribed(row.fleet_id, row.workspace_id, row.name, &row.status))
            .collect()
    }

    /// Active fleets in `tenant` not restricted from Slack, ordered by id.
    /// Used for Slack direct messages and zero-config channel mentions.
    ///
    /// # Errors
    /// Reports a datastore failure or unreadable stored fleet status.
    pub async fn workspace_active_fleets(&self, tenant: &Uuid7) -> Result<Vec<Subscriber>> {
        let mut connection = self.database.acquire().await?;
        let rows: Vec<CandidateRow> = sqlx::query_as(sql::SELECT_WORKSPACE_ACTIVE_FLEETS)
            .bind(tenant)
            .bind(FleetStatus::Active.as_str())
            .bind(namespace::VAULT)
            .bind(SERVICE_SLACK)
            .fetch_all(connection.as_mut())
            .await
            .map_err(error::query("resolve active workspace fleets"))?;
        drop(connection);

        rows.into_iter()
            .map(|row| subscribed(row.fleet_id, row.workspace_id, row.name, &row.status))
            .collect()
    }

    /// Resolves the owning workspace of `fleet`, or `None` if absent.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn fleet_workspace(&self, fleet: &Uuid7) -> Result<Option<Uuid7>> {
        let mut connection = self.database.acquire().await?;
        sqlx::query_scalar(sql::SELECT_FLEET_WORKSPACE)
            .bind(fleet)
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query("resolve fleet workspace"))
    }

    /// Checks whether Slack user `(team_id, user_id)` is linked to a current
    /// member of `workspace` in `connector.person_links` (`M269_002` §3).
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn slack_person_allowed(
        &self,
        workspace: &Uuid7,
        team_id: &str,
        user_id: &str,
    ) -> Result<bool> {
        let actor = format!("slack:{team_id}:{user_id}");
        let mut connection = self.database.acquire().await?;
        sqlx::query_scalar(sql::SELECT_SLACK_PERSON_ALLOWED)
            .bind(workspace)
            .bind(&actor)
            .bind(SERVICE_SLACK)
            .bind(afd_connector::slack::PERSON_ACTOR_PATTERN)
            .bind(afd_connector::slack::PERSON_ACTOR_SEPARATOR)
            .fetch_one(connection.as_mut())
            .await
            .map_err(error::query("check slack person link"))
    }
}

#[derive(Debug, sqlx::FromRow)]
struct CandidateRow {
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    name: String,
    status: String,
}

/// One candidate fleet as routing reads it.
///
/// # Errors
/// Refuses an unknown stored fleet status.
pub(crate) fn subscribed(
    fleet: Uuid7,
    workspace: Uuid7,
    name: impl Into<String>,
    stored_status: &str,
) -> Result<Subscriber> {
    let status = error::stored_status(stored_status)?;
    Ok(Subscriber {
        fleet,
        workspace,
        name: name.into(),
        runnable: status.is_runnable(),
    })
}

#[cfg(test)]
mod tests;
