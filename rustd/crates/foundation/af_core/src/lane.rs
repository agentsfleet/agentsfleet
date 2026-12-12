//! Execution lane types, lifecycle statuses, and workspace isolation modes.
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
    /// An active runner attempt holds this lane's `fencing_token`.
    pub const RUNNING: &str = "running";
    /// Terminal completed state (used by subagent and finished task lanes).
    pub const COMPLETED: &str = "completed";
    /// Terminal failed state.
    pub const FAILED: &str = "failed";
    /// Terminal cancelled state.
    pub const CANCELLED: &str = "cancelled";
}

/// Workspace checkout isolation modes stored in `loops.threads.workspace_mode`.
pub mod workspace_mode {
    /// Share the parent's workspace checkout directly.
    pub const INHERIT: &str = "inherit";
    /// Share object storage with an isolated working copy.
    pub const SHARE: &str = "share";
    /// Independent branched checkout.
    pub const BRANCH: &str = "branch";
}
