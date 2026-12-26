//! Native process cleanup and guest agent reply deadlines shared by both ends.

use std::time::Duration;

/// How long a process group has between TERM and KILL.
// limit: TL08
pub const KILL_GRACE: Duration = Duration::from_secs(2);
/// How long output pipes may stay open after their leader ends.
/// Waiting on the writer is separate from waiting on an open process pipe;
/// the caller's ending deadline also bounds that reply delivery.
// limit: TL08
pub const DRAIN_GRACE: Duration = Duration::from_secs(2);
/// How long a native RPC waits for the guest agent's reply.
// limit: TL09
pub const CALL_DEADLINE: Duration = Duration::from_secs(30);
