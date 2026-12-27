//! `[runner]`: the listener, the stream buffers, run lifetime, recovery and
//! scheduling a runner host is held to.

use garde::Validate;
use serde::Deserialize;

use crate::config::tuning::RunnersTuning;

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Runner {
    #[garde(dive)]
    pub listener: Listener,
    #[garde(dive)]
    pub stream: Stream,
    #[garde(dive)]
    pub run: Run,
    #[garde(skip)]
    pub health: crate::config::timing::Health,
    #[garde(skip)]
    pub sandboxes: crate::config::timing::Sandboxes,
    #[garde(dive)]
    pub recovery: Recovery,
    #[garde(dive)]
    pub scheduling: Scheduling,
}

impl From<&Runner> for RunnersTuning {
    fn from(runner: &Runner) -> Self {
        Self {
            turns_per_assignment_pass: runner.scheduling.turns_per_assignment_pass,
        }
    }
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Listener {
    #[garde(skip)]
    pub address: Option<String>,
    #[garde(skip)]
    pub tls_cert_file: Option<String>,
    #[garde(skip)]
    pub tls_key_file: Option<String>,
    #[garde(range(min = af_stream::DatagramLimit::MIN_BYTES, max = af_stream::DatagramLimit::MAX_BYTES))]
    pub max_udp_payload_bytes: Option<usize>,
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Stream {
    #[garde(dive)]
    pub control: ControlBuffer,
    #[garde(dive)]
    pub data: DataBuffer,
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct ControlBuffer {
    #[garde(range(min = af_stream::MemoryLimits::MIN_CONTROL_BUFFER_BYTES, max = af_stream::MemoryLimits::MAX_BUFFER_BYTES))]
    pub max_buffered_bytes: Option<usize>,
}

/// Its floor holds one maximum work or report frame in each direction.
#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct DataBuffer {
    #[garde(range(min = af_stream::MemoryLimits::MIN_DATA_BUFFER_BYTES, max = af_stream::MemoryLimits::MAX_BUFFER_BYTES))]
    pub max_buffered_bytes: Option<usize>,
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Run {
    #[garde(range(min = afd_runner::timing::MIN_RUN_SECONDS))]
    pub ttl_seconds: Option<u64>,
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Recovery {
    #[garde(skip)]
    pub resume_from_checkpoint: Option<bool>,
}

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Scheduling {
    #[garde(range(min = 1))]
    pub max_concurrent_recovery_assignments: Option<usize>,
    /// Waiting turns considered per assignment pass.
    #[garde(range(min = 1))]
    pub turns_per_assignment_pass: usize,
}

impl Default for Scheduling {
    fn default() -> Self {
        let runners = RunnersTuning::default();
        Self {
            max_concurrent_recovery_assignments: None,
            turns_per_assignment_pass: runners.turns_per_assignment_pass,
        }
    }
}
