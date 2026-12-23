//! What a resumed run is told of what its save does not show: finished calls,
//! stopped background daemons, and a reply whose question was never saved.

use std::fmt::Write as _;

use af_wire::run::EarlierCall;
use guffbolt::Message;

use super::Harness;
use crate::engine::StoppedDaemon;

/// What follows a reply no call waits for. The question may stand above it,
/// asked in words or answered by a run this one replaces, or the save may be
/// from before it was asked: a bare "yes" would then read as leave for
/// whatever the model does next.
const IF_LOST: &str = "If the question this answers is not in the conversation above, it was not \
                       saved. Ask it again before you act on this reply.";

impl Harness<'_, '_> {
    /// Hands the person's `answer` to the call that asked, or, when none
    /// waits, to the model as their message.
    pub(super) fn answered(&mut self, answer: &str) {
        let answer = self.shared.mask(answer).into_owned();
        let waited = self.driver.resume(&mut self.transcript, answer.clone());
        if waited.is_none() {
            let told = format!("The person replied: {answer}\n\n{IF_LOST}");
            self.transcript.push(Message::user(told));
        }
    }
}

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
