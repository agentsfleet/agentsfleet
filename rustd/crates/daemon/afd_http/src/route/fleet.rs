//! Routes beneath a fleet inside one workspace.
//!
//! Split from [`super::workspace`] along the seam the paths already draw:
//! everything here is addressed by a fleet id as well as a workspace id, and
//! everything there is not. The split keeps both tables to a size a reviewer
//! can hold, which matters more here than anywhere else — this is where the
//! capability ladder does most of its work.

use afd_auth::Scope;

use super::path::fleet_path;
use super::{Guard, RouteClass, RouteMeta, Scopes, Verb};

const FLEET_READ: &[Scope] = &[Scope::FleetRead];
const FLEET_WRITE: &[Scope] = &[Scope::FleetWrite];
const FLEET_ADMIN: &[Scope] = &[Scope::FleetAdmin];
const SCHEDULE_READ: &[Scope] = &[Scope::ScheduleRead];
const SCHEDULE_WRITE: &[Scope] = &[Scope::ScheduleWrite];
const ACCESS_READ: &[Scope] = &[Scope::AccessRead];
const ACCESS_WRITE: &[Scope] = &[Scope::AccessWrite];
const APPROVAL_RESOLVE: &[Scope] = &[Scope::ApprovalResolve];

/// A route addressed by workspace AND fleet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FleetRoute {
    /// One fleet: read it, change it, or delete it.
    Detail,
    /// The fleet's message thread.
    Messages,
    /// Current durable objectives belonging to this fleet.
    DurableTasks,
    /// One durable objective and its accepted success criteria.
    DurableTask,
    /// Workspace files recorded in a durable task's latest committed checkpoint.
    DurableTaskFiles,
    /// Download one workspace file from a durable task's latest committed checkpoint.
    DurableTaskFileDownload,
    /// The fleet's hosted schedules.
    Schedules,
    /// One hosted schedule.
    Schedule,
    /// The fleet's turn history.
    Turns,
    /// The fleet's live turn stream.
    TurnsStream,
    /// One turn: read it, or stop it.
    Turn,
    /// One tool call of a turn, in full.
    Item,
    /// Save a stored input from one turn.
    UploadDownload,
    /// Download one immutable result of a settled run.
    ArtifactDownload,
    /// What the fleet remembers.
    Memories,
    /// One memory entry.
    Memory,
    /// The fleet's two shared-memory grants.
    MemoryAccess,
    /// The fleet's effective workspace access and active restrictions.
    Access,
    /// Adding an explicit access restriction on the fleet.
    AccessRestrictions,
    /// Removing an access restriction (restores workspace access and approves any open restore card).
    AccessRestriction,
    /// The fleet's configured checkout repositories.
    Repositories,
    /// Updating or removing one checkout repository on the fleet.
    Repository,
    /// What may wake the fleet besides its schedules.
    Triggers,
    /// Removing one trigger.
    Trigger,
    /// Cross-turn asynchronous subagent lanes belonging to this fleet.
    Subagents,
}

impl FleetRoute {
    /// Every fleet route.
    pub const ALL: &'static [Self] = &[
        Self::Detail,
        Self::Messages,
        Self::DurableTasks,
        Self::DurableTask,
        Self::DurableTaskFiles,
        Self::DurableTaskFileDownload,
        Self::Schedules,
        Self::Schedule,
        Self::Turns,
        Self::TurnsStream,
        Self::Turn,
        Self::Item,
        Self::UploadDownload,
        Self::ArtifactDownload,
        Self::Memories,
        Self::Memory,
        Self::MemoryAccess,
        Self::Access,
        Self::AccessRestrictions,
        Self::AccessRestriction,
        Self::Repositories,
        Self::Repository,
        Self::Triggers,
        Self::Trigger,
        Self::Subagents,
    ];

    /// The verbs this route identity serves.
    ///
    /// No `PUT` sits beside either `PATCH`. A fleet and a schedule are both
    /// edited field by field, and a whole-row replace would let a caller
    /// silently drop the upstream handle the schedule sync reconciles against.
    #[must_use]
    pub const fn verbs(self) -> &'static [Verb] {
        match self {
            Self::DurableTasks
            | Self::DurableTaskFiles
            | Self::DurableTaskFileDownload
            | Self::Turns
            | Self::TurnsStream
            | Self::Item
            | Self::UploadDownload
            | Self::Memories
            | Self::Access
            | Self::Triggers
            | Self::Subagents => &[Verb::Get],
            Self::AccessRestrictions => &[Verb::Post],
            Self::DurableTask | Self::Turn | Self::ArtifactDownload => &[Verb::Get, Verb::Patch],
            Self::Memory | Self::AccessRestriction | Self::Trigger => &[Verb::Delete],
            Self::Repository => &[Verb::Patch, Verb::Delete],
            Self::MemoryAccess => &[Verb::Patch],
            Self::Messages | Self::Schedules | Self::Repositories => &[Verb::Get, Verb::Post],
            Self::Detail | Self::Schedule => &[Verb::Get, Verb::Patch, Verb::Delete],
        }
    }

    /// The route's guard, class, template and scope rungs, as one table row.
    #[must_use]
    pub const fn meta(self) -> RouteMeta {
        let meta = RouteMeta::new(Guard::Bearer, self.class(), self.template(), self.scopes());
        if matches!(self, Self::Messages | Self::Memory | Self::TurnsStream) {
            meta.with_browser_cors()
        } else {
            meta
        }
    }

    /// The turn tail streams; everything else answers once. Exhaustive
    /// rather than a wildcard, so a new route has to say which it is.
    const fn class(self) -> RouteClass {
        match self {
            Self::TurnsStream => RouteClass::Stream,
            Self::Detail
            | Self::Messages
            | Self::DurableTasks
            | Self::DurableTask
            | Self::DurableTaskFiles
            | Self::DurableTaskFileDownload
            | Self::Schedules
            | Self::Schedule
            | Self::Turns
            | Self::Turn
            | Self::Item
            | Self::UploadDownload
            | Self::ArtifactDownload
            | Self::Memories
            | Self::Memory
            | Self::MemoryAccess
            | Self::Access
            | Self::AccessRestrictions
            | Self::AccessRestriction
            | Self::Repositories
            | Self::Repository
            | Self::Triggers
            | Self::Trigger
            | Self::Subagents => RouteClass::Api,
        }
    }

    /// Where the route is mounted, under the fleet.
    const fn template(self) -> &'static str {
        match self {
            Self::Detail => fleet_path!(""),
            Self::Messages => fleet_path!("/messages"),
            Self::DurableTasks => fleet_path!("/durable_tasks"),
            Self::DurableTask => fleet_path!("/durable_tasks/{durable_task_id}"),
            Self::DurableTaskFiles => fleet_path!("/durable_tasks/{durable_task_id}/files"),
            Self::DurableTaskFileDownload => {
                fleet_path!("/durable_tasks/{durable_task_id}/files/download")
            }
            Self::Schedules => fleet_path!("/schedules"),
            Self::Schedule => fleet_path!("/schedules/{schedule_id}"),
            Self::Turns => fleet_path!("/turns"),
            Self::TurnsStream => fleet_path!("/turns/stream"),
            Self::Turn => fleet_path!("/turns/{turn_id}"),
            Self::UploadDownload => fleet_path!("/turns/{turn_id}/uploads/{upload_id}/download"),
            Self::ArtifactDownload => {
                fleet_path!("/turns/{turn_id}/artifacts/{artifact_id}/download")
            }
            Self::Item => fleet_path!("/turns/{turn_id}/items/{item_id}"),
            Self::Memories => fleet_path!("/memories"),
            Self::Memory => fleet_path!("/memories/{key}"),
            Self::MemoryAccess => fleet_path!("/memory-access"),
            Self::Access => fleet_path!("/access"),
            Self::AccessRestrictions => fleet_path!("/access-restrictions"),
            Self::AccessRestriction => {
                fleet_path!("/access-restrictions/{access_restriction_id}")
            }
            Self::Repositories => fleet_path!("/repositories"),
            Self::Repository => fleet_path!("/repositories/{repository_id}"),
            Self::Triggers => fleet_path!("/triggers"),
            Self::Trigger => fleet_path!("/triggers/{trigger_id}"),
            Self::Subagents => fleet_path!("/subagents"),
        }
    }

    /// Reading a thread is a read and steering it is a write; deleting the
    /// fleet outranks both. Forgetting a memory takes the write scope because
    /// it mutates what the fleet knows — it is not a lifecycle transition, so
    /// it is not `fleet:admin`.
    const fn scopes(self) -> Scopes {
        match self {
            Self::Detail => Scopes::rwa(FLEET_READ, FLEET_WRITE, FLEET_ADMIN),
            // Who may read and publish shared memory is an edit to the fleet,
            // not a lifecycle transition, so it takes the write scope; so does
            // removing what may wake it.
            Self::Memory | Self::MemoryAccess | Self::Repository | Self::Trigger => {
                Scopes::Always(FLEET_WRITE)
            }
            // Stopping a turn is steering the fleet, so it takes the write
            // scope its messages take.
            Self::Messages
            | Self::DurableTask
            | Self::Turn
            | Self::Repositories
            | Self::ArtifactDownload => Scopes::rw(FLEET_READ, FLEET_WRITE),
            Self::Schedules | Self::Schedule => Scopes::rw(SCHEDULE_READ, SCHEDULE_WRITE),
            Self::DurableTasks
            | Self::DurableTaskFiles
            | Self::DurableTaskFileDownload
            | Self::Turns
            | Self::TurnsStream
            | Self::Item
            | Self::UploadDownload
            | Self::Memories
            | Self::Triggers
            | Self::Subagents => Scopes::Always(FLEET_READ),
            Self::Access => Scopes::Always(ACCESS_READ),
            Self::AccessRestrictions => Scopes::Always(ACCESS_WRITE),
            // Removing a restriction lifts the block and resolves any open
            // restore card as approved, so it requires `approval:resolve`.
            Self::AccessRestriction => Scopes::Always(APPROVAL_RESOLVE),
        }
    }
}
