//! Durable receipts join the fleet history without admitting or executing work.

use af_core::{id::Uuid7, turn::status::RECORDED};
use afd_api_wire::activity::{FleetActivity, SAVE_REFUSED_FOR_SIZE, SAVE_RESUMED, SaveScope};
use afd_bus::Handle;
use futures_util::StreamExt as _;
use serde::Serialize;
use sqlx::{PgConnection, Postgres, Transaction};

use crate::view::Result;

/// The history-only event type, distinct from every runnable trigger type.
pub const EVENT_TYPE_ACTIVITY: &str = "activity";
/// Receipts describe system facts rather than messages from a person or runner.
pub const ACTOR_ACTIVITY: &str = "system";
/// Fleets told about one commit's receipts at once, when
/// `[server] max_live_activity_notices` names nothing else.
pub const DEFAULT_ACTIVITY_NOTICES: usize = 16;

/// Where receipts are announced, and how many fleets are told at once.
#[derive(Debug, Clone)]
pub struct Notices {
    streams: Handle,
    fanout: usize,
}

impl Notices {
    /// Announces on `streams`, telling at most `fanout` fleets at once.
    #[must_use]
    pub const fn new(streams: Handle, fanout: usize) -> Self {
        Self { streams, fanout }
    }

    /// The bus the announcements go out on.
    #[must_use]
    pub const fn streams(&self) -> &Handle {
        &self.streams
    }

    /// How many fleets are told at once.
    #[must_use]
    pub const fn fanout(&self) -> usize {
        self.fanout
    }
}

/// Unpublished recipients produced by a receipt write; consumed by [`commit`].
#[derive(Debug, Default)]
#[must_use = "commit the receipt transaction with its announcement"]
pub struct Announcement {
    fleets: Vec<Uuid7>,
}

impl Announcement {
    /// Combines receipt writes owned by the same transaction.
    pub fn append(&mut self, other: Self) {
        self.fleets.extend(other.fleets);
    }

    /// Tells open tails, after the owning transaction committed on a
    /// connection the caller holds. Failure preserves reload.
    pub async fn announce_on(mut self, streams: &Handle) {
        self.fleets.sort_unstable();
        self.fleets.dedup();
        for fleet in self.fleets {
            announce(streams, &fleet).await;
        }
    }
}

/// Commits receipt writes, releases their owned connection, then notifies open tails.
///
/// # Errors
/// A refused commit publishes nothing. Notification failures leave history durable.
pub async fn commit(
    transaction: Transaction<'static, Postgres>,
    mut announcement: Announcement,
    notices: Option<&Notices>,
) -> Result<(), sqlx::Error> {
    transaction.commit().await?;
    announcement.fleets.sort_unstable();
    announcement.fleets.dedup();
    if let Some(notices) = notices {
        let streams = notices.streams();
        futures_util::stream::iter(announcement.fleets)
            .for_each_concurrent(notices.fanout(), async move |fleet| {
                announce(streams, &fleet).await;
            })
            .await;
    }
    Ok(())
}

/// Adds a receipt on the mutation's connection, never on a queue.
///
/// Postgres mints the receipt's identity, a fresh `UUIDv7`, so a repeated write
/// records again (owner's call, Nov 08, 2026). The caller adds its operation
/// context to a statement refusal.
///
/// # Errors
/// Returns the database refusal; the caller's transaction must roll back with it.
pub async fn record_on(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    activity: FleetActivity<'_>,
) -> Result<Announcement, sqlx::Error> {
    sqlx::query(crate::view::sql::INSERT_TURN)
        .bind(fleet)
        .bind(None::<&Uuid7>)
        .bind(workspace)
        .bind(ACTOR_ACTIVITY)
        .bind(EVENT_TYPE_ACTIVITY)
        .bind(sqlx::types::Json(activity))
        .bind(None::<&Uuid7>)
        .bind(RECORDED)
        .execute(connection)
        .await?;
    // A fresh identity never meets a conflict, so every write is a new receipt.
    Ok(Announcement {
        fleets: vec![fleet.clone()],
    })
}

/// Records access storage on active fleets that receive `service`.
///
/// Writes to unrestricted active fleets when `workspace_default` is true, and
/// always to active fleets holding a trigger signed by `service`.
///
/// # Errors
/// Returns the statement refusal so storing access and its receipt roll back together.
pub async fn record_access_on(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    service: &str,
    workspace_default: bool,
) -> Result<Announcement, sqlx::Error> {
    let fleets = sqlx::query_scalar(crate::view::sql::INSERT_ACCESS_ACTIVITY)
        .bind(workspace)
        .bind(service)
        .bind(ACTOR_ACTIVITY)
        .bind(EVENT_TYPE_ACTIVITY)
        .bind(RECORDED)
        .bind(sqlx::types::Json(FleetActivity::AccessSaved {
            service: service.into(),
        }))
        .bind(afd_state::FleetStatus::Active.as_str())
        .bind(afd_api_wire::access::namespace::VAULT)
        .bind(workspace_default)
        .fetch_all(connection)
        .await?;
    Ok(Announcement { fleets })
}

/// Records organization-scoped access storage on active fleets that receive `service`.
///
/// Writes to unrestricted active fleets across `tenant` when `org_default` is true, and
/// always to active fleets holding a trigger signed by `service`.
///
/// # Errors
/// Returns the statement refusal so storing access and its receipt roll back together.
pub async fn record_tenant_access_on(
    connection: &mut PgConnection,
    tenant: &Uuid7,
    service: &str,
    org_default: bool,
) -> Result<Announcement, sqlx::Error> {
    let fleets = sqlx::query_scalar(crate::view::sql::INSERT_TENANT_ACCESS_ACTIVITY)
        .bind(tenant)
        .bind(service)
        .bind(ACTOR_ACTIVITY)
        .bind(EVENT_TYPE_ACTIVITY)
        .bind(RECORDED)
        .bind(sqlx::types::Json(FleetActivity::AccessSaved {
            service: service.into(),
        }))
        .bind(afd_state::FleetStatus::Active.as_str())
        .bind(afd_api_wire::access::namespace::VAULT)
        .bind(org_default)
        .fetch_all(connection)
        .await?;
    Ok(Announcement { fleets })
}

/// One save's size, against the ceiling the daemon holds for its scope.
#[derive(Debug, Clone, Copy)]
pub struct SaveSize<'a> {
    /// Which save it was.
    pub scope: SaveScope,
    /// The task a task save belongs to.
    pub task: Option<&'a Uuid7>,
    /// The unique new bytes the save uploads.
    pub new_bytes: u64,
    /// The ceiling for its scope.
    pub ceiling_bytes: u64,
}

/// Whether a streak of refused saves is open for `scope` (and `task`) in `fleet`.
async fn refusal_open(
    connection: &mut PgConnection,
    fleet: &Uuid7,
    scope: SaveScope,
    task: Option<&Uuid7>,
) -> Result<bool, sqlx::Error> {
    let task = task.map_or_else(String::new, ToString::to_string);
    let latest: Option<bool> = sqlx::query_scalar(crate::view::sql::LATEST_SAVE_NOTICE)
        .bind(fleet)
        .bind(EVENT_TYPE_ACTIVITY)
        .bind(SAVE_REFUSED_FOR_SIZE)
        .bind(SAVE_RESUMED)
        .bind(scope.as_str())
        .bind(task)
        .fetch_optional(connection)
        .await?;
    Ok(latest.unwrap_or(false))
}

/// Records that a save was refused for its size, once per streak: a refusal
/// that meets an open streak writes nothing.
///
/// # Errors
/// Returns the database refusal; the caller's transaction must roll back with it.
pub async fn record_save_refused(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    size: SaveSize<'_>,
) -> Result<Announcement, sqlx::Error> {
    if refusal_open(connection, fleet, size.scope, size.task).await? {
        return Ok(Announcement::default());
    }
    let task = size.task.map(ToString::to_string);
    let announcement = record_on(
        connection,
        workspace,
        fleet,
        FleetActivity::SaveRefusedForSize {
            scope: size.scope,
            new_bytes: size.new_bytes,
            ceiling_bytes: size.ceiling_bytes,
            durable_task_id: task.as_deref().map(Into::into),
            first_refused_at: af_core::clock::now().to_string().into(),
        },
    )
    .await?;
    Ok(announcement)
}

/// Records that a save fit again, when a streak of refused ones was open.
///
/// # Errors
/// Returns the database refusal; the caller's transaction must roll back with it.
pub async fn record_save_resumed(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    scope: SaveScope,
    task: Option<&Uuid7>,
) -> Result<Announcement, sqlx::Error> {
    if !refusal_open(connection, fleet, scope, task).await? {
        return Ok(Announcement::default());
    }
    let task = task.map(ToString::to_string);
    record_on(
        connection,
        workspace,
        fleet,
        FleetActivity::SaveResumed {
            scope,
            durable_task_id: task.as_deref().map(Into::into),
        },
    )
    .await
}

/// Tells `workspace`'s open walls, after the commit that changed it, that its set of
/// fleets changed. A lost notice is owed as a gap, which re-reads every wall.
pub async fn fleets_changed(streams: &Handle, workspace: &Uuid7) {
    let subject = afd_bus::Subject::Fleets(workspace.clone());
    let publication = streams.publish(&subject, "").await;
    afd_bus::observe_notification(&subject, publication);
}

/// Notify open tails after durable history commits; failure preserves reload.
pub async fn announce(streams: &Handle, fleet: &Uuid7) {
    let subject = afd_bus::Subject::ThreadItems(fleet.clone());
    let publication = streams
        .publish_frame(&subject, &Notice::CatchingUp { dropped: 0 })
        .await;
    afd_bus::observe_notification(&subject, publication);
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Notice {
    CatchingUp { dropped: u64 },
}

#[cfg(test)]
mod tests {
    use super::Announcement;

    #[test]
    fn announcement_append_merges_fleets() -> Result<(), Box<dyn std::error::Error>> {
        let mut first = Announcement {
            fleets: vec![af_core::id::Uuid7::parse(
                "01900000-0000-7000-8000-000000000001",
            )?],
        };
        let second = Announcement {
            fleets: vec![af_core::id::Uuid7::parse(
                "01900000-0000-7000-8000-000000000002",
            )?],
        };
        first.append(second);
        assert_eq!(first.fleets.len(), 2);
        Ok(())
    }
}
