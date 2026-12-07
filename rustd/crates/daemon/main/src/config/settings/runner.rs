//! `[runner]`: the listener, the stream buffers, run lifetime, recovery and
//! scheduling a runner host is held to.

use garde::Validate;
use serde::Deserialize;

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

#[derive(Deserialize, Validate)]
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
    /// Maximum concurrent runner connections accepted per transport listener.
    #[garde(range(min = 1))]
    pub max_connections: usize,
    /// Pending QUIC handshake backlog held by the UDP listener.
    #[garde(range(min = 1))]
    pub quic_listen_backlog: usize,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            address: None,
            tls_cert_file: None,
            tls_key_file: None,
            max_udp_payload_bytes: None,
            max_connections: af_stream::server::DEFAULT_MAX_CONNECTIONS,
            quic_listen_backlog: af_stream::server::DEFAULT_QUIC_LISTEN_BACKLOG,
        }
    }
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
    #[garde(range(min = afd_runner::timing::MIN_RUN_SECONDS, max = af_core::timing::MAX_RUN_SECONDS))]
    pub ttl_seconds: Option<u64>,
    /// Renewal ticks between wallet funds checks on plain chat runs.
    #[garde(range(min = 1))]
    pub funds_check_ticks: Option<u64>,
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
    #[garde(range(min = 1, max = 64))]
    pub max_concurrent_recovery_assignments: Option<usize>,
    /// Extra deferred assignment pages scanned per host during recovery drain.
    #[garde(range(min = 1))]
    pub recovery_extra_pages_per_host: usize,
}

impl Default for Scheduling {
    fn default() -> Self {
        Self {
            max_concurrent_recovery_assignments: None,
            recovery_extra_pages_per_host: afd_gateway::RecoverySettings::default()
                .extra_pages_per_host,
        }
    }
}
