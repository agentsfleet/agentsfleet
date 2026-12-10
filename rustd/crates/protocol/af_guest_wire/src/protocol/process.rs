//! Wire types for `process/list` and `process/status`.

use serde::{Deserialize, Serialize};

/// `process/list`: report processes tracked by the guest agent session.
pub const METHOD_LIST_PROCESSES: &str = "process/list";
/// `process/status`: report status and metadata for one tracked process.
pub const METHOD_PROCESS_STATUS: &str = "process/status";

/// Lifecycle state reported for a tracked guest process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessState {
    /// The process or its sub-cgroup is still live.
    Running,
    /// The process and its sub-cgroup have exited.
    Exited,
}

/// `process/list` parameters.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ProcessListParams;

/// Metadata for one guest process returned by `process/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessInfo {
    /// Guest-assigned process identifier.
    pub process_id: u64,
    /// Per-process sub-cgroup directory name when isolated (for example `proc-1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cgroup: Option<String>,
    /// Whether this process was started as a background daemon.
    #[serde(default)]
    pub daemon: bool,
    /// Current lifecycle state.
    pub status: ProcessState,
    /// Elapsed wall time in milliseconds since spawn.
    pub elapsed_ms: u64,
    /// Exit code when exited, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

/// `process/list` result object.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessListResult {
    /// Tracked processes, ordered by `process_id`.
    pub processes: Vec<ProcessInfo>,
}

/// `process/status` parameters.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ProcessStatusParams {
    /// Guest-assigned process identifier.
    pub process_id: u64,
}

/// `process/status` result object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessStatusResult {
    /// Guest-assigned process identifier.
    pub process_id: u64,
    /// Current lifecycle state.
    pub status: ProcessState,
    /// Exit code when exited, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Elapsed wall time in milliseconds since spawn.
    pub elapsed_ms: u64,
    /// Whether this process was started as a background daemon.
    #[serde(default)]
    pub daemon: bool,
    /// Per-process sub-cgroup directory name when isolated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cgroup: Option<String>,
}
