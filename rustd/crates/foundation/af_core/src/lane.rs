//! Execution lane types and lifecycle statuses.
//!
//! Shared between storage (`loops.threads`), scheduling, and runner wire frames so
//! SQL never embeds vocabulary string literals (`STS`).

/// Lane kinds stored in `loops.threads.lane_type`.
pub mod lane_type {
    /// Primary interactive chat lane for a fleet (`id = fleet_id`).
    pub const CHAT: &str = "chat";
    /// Long-running durable task lane (`id = durable_task_id`).
    pub const TASK: &str = "task";
    /// Asynchronous child subagent lane (`parent_lane_id IS NOT NULL`).
    pub const SUBAGENT: &str = "subagent";
}

/// Lane execution states stored in `loops.threads.status`.
pub mod status {
    /// No attempt is active; ready for scheduling when `ready_at IS NOT NULL`.
    pub const IDLE: &str = "idle";
    /// The daemon owns the assignment and has not handed its frame to a writer.
    pub const ASSIGNING: &str = "assigning";
    /// An active runner attempt holds this lane's `fencing_token`.
    pub const RUNNING: &str = "running";
    /// Terminal completed state (used by subagent and finished task lanes).
    pub const COMPLETED: &str = "completed";
    /// Terminal failed state.
    pub const FAILED: &str = "failed";
    /// Terminal cancelled state.
    pub const CANCELLED: &str = "cancelled";
}
