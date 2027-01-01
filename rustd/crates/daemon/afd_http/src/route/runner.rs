//! The runner plane: a host speaking for itself with an `agt_r` token.
//!
//! Every route here is `Guard::RunnerBearer` and every one requires
//! [`afd_auth::Scope::RunnerSelf`]. A tenant credential arriving here is
//! refused before any lookup by [`afd_auth::Plane`] — the boundary is data,
//! not which middleware happened to be mounted, which is what makes it a fact
//! the type system can hold rather than a wiring convention.
//!
//! The operator's view over runners is [`super::runner_ops`].

use af_wire::paths;
use afd_auth::Scope;

use super::{Guard, RouteClass, RouteMeta, Scopes, Verb};

/// What a runner may do on its own behalf. One scope, because the plane IS the
/// authorisation: a runner token is not a capability a person hands out.
const RUNNER_SELF: &[Scope] = &[Scope::RunnerSelf];

/// A runner-plane route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunnerRoute {
    /// The runner reading its own record.
    SelfRecord,
    /// Native runner control, work, report and activity lanes.
    Stream,
    /// Reserve a physical decision with accepted native questions and credit.
    DurableTaskDecisions,
    /// Read complete pending human messages without consuming them.
    DurableTaskInputs,
    /// Accept a per-call model-written durable task binding (`task_start` or `task_input`).
    DurableTaskBindings,
    /// Apply a run-fenced lifecycle control (`pause`, `resume`, `cancel`) to a fleet task.
    DurableTaskControl,
    /// Read-only listing of workspace files in a same-fleet durable task's checkpoint.
    DurableTaskFiles,
    /// Read-only download of one workspace file from a same-fleet durable task's checkpoint.
    DurableTaskFileDownload,
    /// Native exact-head publication and recovery pages.
    DurableTaskEffects,
    /// Read and reconcile one immutable publication.
    DurableTaskEffect,
    /// Source-bound input application and reply receipts.
    DurableTaskInputReceipts,
    /// Native immutable capture plans.
    DurableTaskCheckpoints,
    /// Complete verified manifest publication.
    DurableTaskCheckpoint,
    /// Immutable bounded manifest pages.
    DurableTaskCheckpointPage,
    /// Object registration and bounded restore reads.
    DurableTaskCheckpointObjects,
    /// Frozen ciphertext descriptors and conditional PUT authorization.
    DurableTaskCheckpointUploads,
    /// Restore bootstrap and bounded transfer refresh.
    DurableTaskCheckpointAuthorizations,
    /// Native capture/restore pin renewal.
    DurableTaskCheckpointPin,
    /// Record one original-owner decision result, including late usage.
    DurableTaskDecision,
    /// Minting the per-run credentials a fleet needs.
    CredentialsMint,
    /// Loading a fleet's memory at run start.
    MemoryLoad,
    /// Writing a fleet's memory back.
    MemoryCapture,
    /// Searching a fleet's memory past the window a run was seeded with.
    MemoryRecall,
    /// Keeping each finished tool call's full arguments and output.
    Items,
    /// Store a generated file under the current run fence.
    Artifacts,
    /// The schedules of the fleet a held run runs: listing them, and a
    /// fleet creating its own.
    Schedules,
    /// One schedule the fleet created: changing it, and deleting it.
    Schedule,
    /// One schedule's runs: reading them, and creating one to fire it now.
    ScheduleRuns,
    /// Armed PostgreSQL timers and recurring crons for the held fleet.
    Timers,
    /// One armed timer of the held fleet: cancelling it.
    Timer,
    /// What may wake the held fleet besides its schedules: listing its
    /// triggers, and the fleet adding one.
    Triggers,
    /// One trigger of the held fleet: removing it.
    Trigger,
    /// The held fleet asking a person for a secret or an integration.
    Access,
    /// Platform vendor searches for the held run.
    Searches,
    /// Platform vendor page reads for the held run.
    Extracts,
    /// A line said to the event's thread before the answer.
    Messages,
    /// A push notification delivered by the daemon through a connected provider.
    Notifications,
    /// Work the held fleet puts on another fleet in its workspace.
    Steers,
    /// The fleets of the held fleet's workspace.
    Fleets,
    /// One fleet's recent events, as the held fleet reads them.
    FleetTurns,
    /// Custom subagent roles defined for the held conversation tree.
    SubagentRoles,
    /// Cross-turn asynchronous subagent lanes beneath the held conversation tree.
    Subagents,
    /// One subagent lane beneath the held conversation tree.
    Subagent,
    /// Cross-lane messages between parent, child, and peer subagents.
    SubagentMessages,
}

impl RunnerRoute {
    /// Every runner-plane route.
    pub const ALL: &'static [Self] = &[
        Self::SelfRecord,
        Self::Stream,
        Self::DurableTaskDecisions,
        Self::DurableTaskInputs,
        Self::DurableTaskBindings,
        Self::DurableTaskControl,
        Self::DurableTaskFiles,
        Self::DurableTaskFileDownload,
        Self::DurableTaskEffects,
        Self::DurableTaskEffect,
        Self::DurableTaskInputReceipts,
        Self::DurableTaskCheckpoints,
        Self::DurableTaskCheckpoint,
        Self::DurableTaskCheckpointPage,
        Self::DurableTaskCheckpointObjects,
        Self::DurableTaskCheckpointUploads,
        Self::DurableTaskCheckpointAuthorizations,
        Self::DurableTaskCheckpointPin,
        Self::DurableTaskDecision,
        Self::CredentialsMint,
        Self::MemoryLoad,
        Self::MemoryCapture,
        Self::MemoryRecall,
        Self::Items,
        Self::Artifacts,
        Self::Schedules,
        Self::Schedule,
        Self::ScheduleRuns,
        Self::Timers,
        Self::Timer,
        Self::Triggers,
        Self::Trigger,
        Self::Access,
        Self::Searches,
        Self::Extracts,
        Self::Messages,
        Self::Notifications,
        Self::Steers,
        Self::Fleets,
        Self::FleetTurns,
        Self::SubagentRoles,
        Self::Subagents,
        Self::Subagent,
        Self::SubagentMessages,
    ];

    /// The verbs this route identity serves.
    ///
    /// Reads are the runner asking what it has been given — its own record, a
    /// fleet's memory. Reporting is a `POST` because
    /// each one appends a fact rather than replacing a resource. The schedules
    /// and triggers are the resources a runner manages: collections it lists
    /// and adds to, and members it removes; a schedule is also edited, and its
    /// runs read and created. A checkpoint pin is renewed, and a restore's is
    /// released when the restore ends.
    #[must_use]
    pub const fn verbs(self) -> &'static [Verb] {
        match self {
            Self::DurableTaskCheckpointPage => &[Verb::Get, Verb::Put],
            Self::Subagents => &[Verb::Get, Verb::Post, Verb::Delete],
            Self::Schedules
            | Self::ScheduleRuns
            | Self::Timers
            | Self::Triggers
            | Self::DurableTaskEffects
            | Self::DurableTaskCheckpointObjects => &[Verb::Get, Verb::Post],
            Self::Schedule | Self::DurableTaskCheckpointPin => &[Verb::Patch, Verb::Delete],
            Self::Timer | Self::Trigger | Self::Subagent => &[Verb::Delete],
            Self::DurableTaskDecision | Self::DurableTaskCheckpoint => &[Verb::Patch],
            Self::SelfRecord
            | Self::MemoryLoad
            | Self::DurableTaskInputs
            | Self::DurableTaskFiles
            | Self::DurableTaskFileDownload
            | Self::DurableTaskEffect
            | Self::Fleets
            | Self::FleetTurns => &[Verb::Get],
            Self::Stream
            | Self::CredentialsMint
            | Self::MemoryCapture
            | Self::MemoryRecall
            | Self::Items
            | Self::Artifacts
            | Self::DurableTaskDecisions
            | Self::DurableTaskBindings
            | Self::DurableTaskControl
            | Self::DurableTaskInputReceipts
            | Self::DurableTaskCheckpoints
            | Self::DurableTaskCheckpointUploads
            | Self::DurableTaskCheckpointAuthorizations
            | Self::Messages
            | Self::Notifications
            | Self::Searches
            | Self::Extracts
            | Self::Access
            | Self::Steers
            | Self::SubagentRoles
            | Self::SubagentMessages => &[Verb::Post],
        }
    }

    /// Load and capture share a path and differ by method, so they share an
    /// arm here. They stay two routes because they are two operations — one
    /// reads a fleet's memory at run start, the other writes it back — and
    /// collapsing them would lose the distinction every other table keys on.
    #[must_use]
    pub const fn meta(self) -> RouteMeta {
        let template = match self {
            Self::SelfRecord => paths::RUNNER_SELF,
            Self::Stream => paths::RUNNER_STREAM,
            Self::DurableTaskDecisions => paths::RUN_DURABLE_TASK_DECISIONS,
            Self::DurableTaskInputs => paths::RUN_DURABLE_TASK_INPUTS,
            Self::DurableTaskBindings => paths::RUN_DURABLE_TASK_BINDINGS,
            Self::DurableTaskControl => paths::RUN_DURABLE_TASK_CONTROL,
            Self::DurableTaskFiles => paths::RUN_DURABLE_TASK_FILES,
            Self::DurableTaskFileDownload => paths::RUN_DURABLE_TASK_FILE_DOWNLOAD,
            Self::DurableTaskEffects => paths::RUN_DURABLE_TASK_EFFECTS,
            Self::DurableTaskEffect => paths::RUN_DURABLE_TASK_EFFECT,
            Self::DurableTaskInputReceipts => paths::RUN_DURABLE_TASK_INPUT_RECEIPTS,
            Self::DurableTaskCheckpoints => paths::RUN_DURABLE_TASK_CHECKPOINTS,
            Self::DurableTaskCheckpoint => paths::RUN_DURABLE_TASK_CHECKPOINT,
            Self::DurableTaskCheckpointPage => paths::RUN_DURABLE_TASK_CHECKPOINT_PAGE,
            Self::DurableTaskCheckpointObjects => paths::RUN_DURABLE_TASK_CHECKPOINT_OBJECTS,
            Self::DurableTaskCheckpointUploads => paths::RUN_DURABLE_TASK_CHECKPOINT_UPLOADS,
            Self::DurableTaskCheckpointAuthorizations => {
                paths::RUN_DURABLE_TASK_CHECKPOINT_AUTHORIZATIONS
            }
            Self::DurableTaskCheckpointPin => paths::RUN_DURABLE_TASK_CHECKPOINT_PIN,
            Self::DurableTaskDecision => paths::RUN_DURABLE_TASK_DECISION,
            Self::CredentialsMint => paths::RUNNER_CREDENTIALS_MINT,
            Self::MemoryLoad | Self::MemoryCapture => paths::RUN_MEMORY,
            Self::MemoryRecall => paths::RUN_MEMORY_RECALL,
            Self::Items => paths::RUN_ITEMS,
            Self::Artifacts => paths::RUN_ARTIFACTS,
            Self::Schedules => paths::RUN_SCHEDULES,
            Self::Schedule => paths::RUN_SCHEDULE,
            Self::ScheduleRuns => paths::RUN_SCHEDULE_RUNS,
            Self::Timers => paths::RUN_TIMERS,
            Self::Timer => paths::RUN_TIMER,
            Self::Triggers => paths::RUN_TRIGGERS,
            Self::Trigger => paths::RUN_TRIGGER,
            Self::Searches => paths::RUN_SEARCHES,
            Self::Extracts => paths::RUN_EXTRACTS,
            Self::Access => paths::RUN_ACCESS,
            Self::Messages => paths::RUN_MESSAGES,
            Self::Notifications => paths::RUN_NOTIFICATIONS,
            Self::Steers => paths::RUN_STEERS,
            Self::Fleets => paths::RUN_FLEETS,
            Self::FleetTurns => paths::RUN_FLEET_TURNS,
            Self::SubagentRoles => paths::RUN_SUBAGENT_ROLES,
            Self::Subagents => paths::RUN_SUBAGENTS,
            Self::Subagent => paths::RUN_SUBAGENT,
            Self::SubagentMessages => paths::RUN_SUBAGENT_MESSAGES,
        };
        RouteMeta::new(
            Guard::RunnerBearer,
            match self {
                Self::Stream => RouteClass::Stream,
                _ => RouteClass::Api,
            },
            template,
            Scopes::Always(RUNNER_SELF),
        )
    }
}
