//! Resume prompt notices for finished calls and stopped background daemons.

use std::fmt::Write as _;

use af_wire::run::EarlierCall;

use crate::engine::StoppedDaemon;

/// Each call an earlier run of the turn finished, one line apiece: its tool,
/// what it was called with and what it answered. Empty when there were none.
pub(super) fn finished_note(calls: &[EarlierCall<'_>]) -> String {
    if calls.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n\nAn earlier run of this turn died after finishing these calls; their effects stand, so do not repeat them:",
    );
    for call in calls {
        let args = serde_json::Value::Object(call.arguments.clone());
        let _written = write!(out, "\n- {} {args} -> {}", call.tool, call.output).is_ok();
    }
    out
}

/// Notice injected on resume when the previous run had `daemon = true`
/// processes that stopped during turn-end stop or host migration.
pub(super) fn daemon_stopped_note(daemons: &[StoppedDaemon]) -> String {
    if daemons.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n\n[daemon_stopped_on_migrate] Previous background daemon processes stopped when the sandbox stopped or migrated; restart any that are still needed:",
    );
    for daemon in daemons {
        let _written = write!(
            out,
            "\n- process_id {}: {}",
            daemon.process_id, daemon.command_line
        )
        .is_ok();
    }
    out
}
