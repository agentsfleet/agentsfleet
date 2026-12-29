//! Work read from the turn ledger under the fleet's current fence.

use crate::run::affinity::Fence;
use crate::run::installed::FleetWithSession;
use crate::run::turn::Received;
use af_core::id::Uuid7;
use jiff::Timestamp;

/// Whether the work was pulled fresh or taken back from a dead holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A previously unissued turn.
    Fresh,
    /// A dead holder's event, re-held. The delivery gates it again, and the
    /// new run bills what it runs.
    Reassigned,
}

impl Kind {
    /// The wire spelling the audit row records.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Reassigned => "reassigned",
        }
    }
}

/// The chosen work: an assigned fleet, its fence, and the event to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acquired {
    /// Previous issued attempt, for diagnostics; recovery uses stable event/task identity.
    pub predecessor_run_id: Option<Uuid7>,
    /// The `loops.threads` row this assignment holds (`fleet_id` for chat, `durable_task_id`
    /// for tasks, or minted `UUIDv7` for cross-turn subagents).
    pub lane_id: Uuid7,
    /// The lane category (`chat`, `task`, `subagent`).
    pub lane_type: String,
    /// Parent lane identifier when `lane_type == "subagent"`.
    pub parent_lane_id: Option<Uuid7>,
    /// Per-invocation subagent role label.
    pub role_name: Option<String>,
    /// Optional subagent model override validated at spawn time.
    pub model_override: Option<String>,
    /// Workspace isolation mode (`inherit`, `share`, `branch`) for subagent lanes.
    pub workspace_mode: Option<String>,
    /// Immutable spawn-time subagent specification.
    pub subagent_spec: Option<crate::subagent::SubagentSpec>,
    /// The fleet whose thread this runner now holds.
    pub fleet_id: Uuid7,
    /// The durable task whose fence row this runner holds, or `None` for the
    /// fleet's chat row.
    pub durable_task_id: Option<Uuid7>,
    /// The assignment's token, which the issued run row carries.
    pub fence: Fence,
    /// When the assignment lapses.
    pub held_until: Timestamp,
    /// How the work was obtained.
    pub kind: Kind,
    /// The event to execute — the turn ledger's LOGICAL id, which the
    /// row, the run, the ledger and every read address.
    pub turn_id: Uuid7,
    /// Who raised it.
    pub actor: String,
    /// Whether this turn owes a dashboard reply to another fleet.
    pub addressed: bool,
    /// Its type.
    pub event_type: String,
    /// Its body, as stored.
    pub request_json: String,
    /// The workspace it belongs to.
    ///
    /// A `Uuid7` and not a `String`: it lands in a `uuid` column, and parsing
    /// it HERE — once, at the boundary — is what stops every downstream writer
    /// re-parsing it and each deciding for itself what a malformed value means.
    /// Interior code that trusts its types needs no defensive re-check.
    pub workspace_id: Uuid7,
    /// When the producer raised it.
    ///
    /// An instant rather than a bare `i64`, because the run row binds four
    /// other integers beside it and two transposed compile clean.
    pub turn_created_at: Timestamp,
    /// Whether the runner runs this event in the sandbox it keeps parked for the
    /// fleet. Only a fresh event whose assignment found this runner's park live: a
    /// reassigned event's first attempt may have run in that sandbox, so it
    /// starts clean.
    pub resume_park: bool,
    /// Whether this turn was delivered on an earlier attempt.
    pub redelivered: bool,
    /// How many runs this turn was issued before this assignment. A report
    /// settles its event, so each one is a run that lapsed without reporting.
    pub earlier_runs: i64,
    /// What the assignment statement read and wrote beside the thread.
    pub opened: Opened,
}

impl Acquired {
    /// The `loops.threads` row id this assignment holds: chat lane (`fleet_id`),
    /// task lane (`durable_task_id`), or subagent lane (`lane_id`).
    #[must_use]
    pub fn thread_row_id(&self) -> &Uuid7 {
        &self.lane_id
    }

    /// Whether this assignment executes a cross-turn async subagent lane.
    #[must_use]
    pub fn is_subagent(&self) -> bool {
        self.lane_type == af_core::lane::lane_type::SUBAGENT
    }
}

/// Whether an assigned head belongs to a durable task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadKind {
    /// A chat message: the issue reads no task source.
    Plain,
    /// A durable task's turn: the issue reads its task source and
    /// attaches it.
    DurableTask,
}

/// Origin metadata projected by the lane-claim / head-assignment statement so
/// fresh turns derive `task_source` without a follow-up `select_origin_turn` read.
#[derive(Debug, Default, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct HeadOrigin {
    /// Producer recorded on the head turn, if any.
    pub producer: Option<String>,
    /// Parent turn this turn resumes, or `None` for a fresh root turn.
    pub resumes_turn_id: Option<Uuid7>,
    /// Whether `app.slack_person_allowed` passed for a fresh Slack mention head turn.
    pub slack_person_allowed: bool,
}

/// The fleet the assignment statement read, and the event row it opened.
///
/// One statement assigns the thread, reads the fleet and its setup, and stamps
/// and opens the turn's event, so nothing after the
/// assignment reads any of these again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    /// Whether this delivery opened the event row, and the counters it read.
    pub received: Received,
    /// The payer: `fleet.fleets.tenant_id`, which the workspace's tenant key
    /// constrains to the workspace's own tenant.
    pub tenant_id: Uuid7,
    /// The catalogue version the assignment read, which prices and platform
    /// resolutions are keyed on.
    pub catalogue_version: i64,
    /// The active platform default's versions, when one is active: the key the
    /// platform resolution is cached under.
    pub platform_key: Option<afd_credential::provider::cache::PlatformKeyKey>,
    /// Whether the fleet's runs read and publish workspace-shared memory.
    pub memory: afd_api_wire::fleet::MemoryAccess,
    /// Whether a later message waited in the head's conversation when the
    /// assignment read it. False lets the run skip its first fold ask.
    pub inputs_waiting: bool,
    /// Whether the head turn belongs to a durable task.
    pub head: HeadKind,
    /// Whether this turn may resolve a turn-level recovery checkpoint (either
    /// it holds a head checkpoint or answers an asking turn that may hold one).
    pub may_resume_checkpoint: bool,
    /// Whether the run can be judged: the host is task-capable and has a
    /// decision profile selected, so the run may start and join durable tasks.
    pub judged: bool,
    /// The host's `run_version` observed when the assignment claimed the lane,
    /// rechecked under the host lock at issue time unless an explicit ticket
    /// overrides it.
    pub host_run_version: i64,
    /// Producer, continuation parent, and Slack allowlist check read with the head turn.
    pub origin: HeadOrigin,
    /// The fleet row and its session, as the assignment read them.
    pub(crate) setup: FleetWithSession,
}

#[cfg(test)]
impl Opened {
    /// A first delivery of an active fleet, for a unit test.
    pub(crate) fn unread(workspace_id: Uuid7, tenant_id: Uuid7) -> Self {
        Self {
            received: Received {
                delivery: crate::run::turn::Delivery::First,
                counters: None,
                opened_at: Timestamp::UNIX_EPOCH,
            },
            tenant_id,
            catalogue_version: 0,
            platform_key: None,
            memory: afd_api_wire::fleet::MemoryAccess::default(),
            inputs_waiting: true,
            head: HeadKind::DurableTask,
            may_resume_checkpoint: false,
            judged: false,
            host_run_version: 0,
            origin: HeadOrigin::default(),
            setup: FleetWithSession::active(workspace_id),
        }
    }
}
