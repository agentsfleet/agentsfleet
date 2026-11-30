//! The `agentsfleet-guest` binary started anywhere but as a microVM's first
//! process, which is how a host or a test reaches it.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
)]

use std::process::{Command, Output};

use af_guest_wire::{GuestEntry, Sizes};

/// What the binary does when it is started with `arguments`.
fn started(arguments: &[std::ffi::OsString]) -> (Output, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_agentsfleet-guest"))
        .args(arguments)
        .output()
        .unwrap();
    let logged = String::from_utf8(output.stderr.clone()).unwrap();
    (output, logged)
}

/// The flags the engine writes are read, and a process that is not the first
/// one refuses before it mounts anything: it logs why on its error stream,
/// which is the guest's console, and ends in failure.
#[test]
fn the_agent_started_by_hand_logs_why_it_refuses_and_ends_in_failure() {
    let entry = GuestEntry::new(4096, 37, Sizes::DEFAULT);

    let (output, logged) = started(&entry.arguments());

    assert_eq!(output.status.code(), Some(1));
    assert!(logged.contains("the guest agent stopped"), "{logged}");
    assert!(logged.contains("guest_failed"), "{logged}");
    assert!(logged.contains("UZ-INTERNAL-003"), "{logged}");
    assert!(logged.contains("not process 1"), "{logged}");
    assert!(output.stdout.is_empty(), "the console is the error stream");
}

/// A flag the engine does not write is refused by the parser before the agent
/// does anything, and says which.
#[test]
fn a_flag_the_engine_does_not_write_is_refused_by_name() {
    let (output, logged) = started(&["--no-such-flag".into()]);

    assert_eq!(output.status.code(), Some(2));
    assert!(logged.contains("--no-such-flag"), "{logged}");
}
