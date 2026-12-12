//! One session protocol over the runner's HTTP/3 and HTTP/2 carriers.

mod down;
mod up;

pub use down::{Answer, Down, HeartbeatAckResponse, UsageAckResponse};
pub use up::Up;

/// The one revision this build speaks, negotiated before the server accepts
/// a runner session; a runner sending any other is refused at hello.
///
/// Active runs renew via one host-connection heartbeat (`Heartbeat` / `HeartbeatAck`),
/// model completions stream via `UsageReport` / `UsageAck`, inbox wakeups arrive
/// via `InboxReady`, and a saved repository base wakes its waiters via `BaseReady`.
pub const VERSION: &str = "agentsfleet.runner.v11";
/// Application version; independent of the negotiated HTTP version.
pub const VERSION_HEADER: &str = "agentsfleet-runner-protocol";
/// Which independently flow-controlled request this stream serves.
pub const STREAM_KIND_HEADER: &str = "agentsfleet-runner-kind";
/// Previous owner on a reconnecting control stream; current owner on secondary streams.
pub const CONNECTION_HEADER: &str = "agentsfleet-runner-connection";
/// Maximum JSON payload on the work, reports and progress streams.
///
/// It excludes the four-byte length prefix. Both directions share one data
/// budget, so its 64 MiB default holds one frame this large each way. A run
/// carrying a message at the text ceiling and at its widest escape, beside
/// its whole memory window, fits; history past the frame is dropped oldest
/// first.
pub const MESSAGE_BYTES_MAX: usize = 32 * 1024 * 1024;
/// Maximum JSON payload on the control stream. Control carries no text a
/// person wrote, and its memory pool is sized for frames this large.
pub const CONTROL_MESSAGE_BYTES_MAX: usize = 2 * 1024 * 1024;
/// The host worker bound also limits running runs and renewal entries.
pub const RUNS_MAX: usize = crate::runner::PARKED_MAX;
/// Pending request identifiers retained by one session.
pub const PENDING_MAX: usize = 256;

/// Independent HTTP request streams within one authenticated connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreamKind {
    /// Assignments, cancellation, renewals and small request/answer exchanges.
    Control,
    /// Assignments and folded inputs, independently flow-controlled from control.
    Work,
    /// Durable terminal reports and their acknowledgements.
    Reports,
    /// Bounded, expendable live progress.
    Progress,
}

impl StreamKind {
    /// Every kind required before the session can accept work.
    pub const ALL: [Self; 4] = [Self::Control, Self::Work, Self::Reports, Self::Progress];

    /// The largest payload a frame of this kind may carry.
    #[must_use]
    pub const fn message_bytes_max(self) -> usize {
        match self {
            Self::Control => CONTROL_MESSAGE_BYTES_MAX,
            Self::Work | Self::Reports | Self::Progress => MESSAGE_BYTES_MAX,
        }
    }

    /// Header spelling, shared by both carriers and the server.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Work => "work",
            Self::Reports => "reports",
            Self::Progress => "progress",
        }
    }

    /// Refuses an unsupported kind without substituting a default.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "control" => Some(Self::Control),
            "work" => Some(Self::Work),
            "reports" => Some(Self::Reports),
            "progress" => Some(Self::Progress),
            _ => None,
        }
    }
}
