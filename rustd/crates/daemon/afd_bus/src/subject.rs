use af_core::id::Uuid7;

/// Signal addresses; each adapter owns their physical spelling.
///
/// Each thread belongs to one fleet and is named by the fleet's id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subject {
    /// A ready execution lane is waiting to be claimed (`FOR UPDATE SKIP LOCKED`).
    /// Broadcast to every daemon replica (no queue group) so replicas with matching
    /// runner tags claim disjoint lanes without cross-replica drop hazards.
    LaneReady,
    /// A queued turn is waiting on this thread. Every replica reads every
    /// thread's wake through one wildcard subscription.
    ThreadWake(Uuid7),
    /// Live items and frames for one thread's open streams.
    ThreadItems(Uuid7),
    /// Recheck or cancellation for one runner host.
    RunnerCommand(Uuid7),
    /// An owed delivery was committed; a worker should claim now rather than
    /// at its next pass. Lossy: a missed ping costs one pass.
    DeliveryWake,
    /// A PostgreSQL timer row was inserted or moved earlier; `TimerDispatcher`
    /// should check due timers instead of waiting for its next deadline.
    TimersWake,
    /// A settled turn was enqueued in `memory.ingest_jobs`; `memory:ingest`
    /// workers should claim now instead of sleeping until a backoff/heartbeat deadline.
    MemoryIngestWake,
    /// Checkpoint state changed (delete, abandon, retire, key rotation, fleet purge);
    /// `checkpoint_maintenance` should run a pass instead of sleeping.
    CheckpointMaintenanceWake,
    /// An account's members changed; every open stream in the account re-reads
    /// whether its viewer may still watch. Payload-free.
    Members(Uuid7),
    /// A workspace gained or lost a fleet; its open walls re-read the set.
    /// Payload-free.
    Fleets(Uuid7),
    /// Frames on any subject may be missing; every reader re-reads Postgres.
    Gap,
}

impl Subject {
    /// Bounded spelling for telemetry labels; identifiers never become labels.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::LaneReady => "lane_ready",
            Self::ThreadWake(_) => "thread_wake",
            Self::ThreadItems(_) => "thread_items",
            Self::RunnerCommand(_) => "runner_command",
            Self::DeliveryWake => "delivery_wake",
            Self::TimersWake => "timers_wake",
            Self::MemoryIngestWake => "memory_ingest_wake",
            Self::CheckpointMaintenanceWake => "checkpoint_maintenance_wake",
            Self::Members(_) => "members",
            Self::Fleets(_) => "fleets",
            Self::Gap => "gap",
        }
    }
}
