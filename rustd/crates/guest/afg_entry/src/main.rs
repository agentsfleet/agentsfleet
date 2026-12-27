//! `agentsfleet-guest`: the in-VM agent, a Firecracker microVM's first
//! process.
//!
//! The guest kernel starts it as `/init`, the one file in the guest's
//! initramfs, with the flags the engine wrote after `--` on its command line
//! (`af_guest_wire::GuestEntry`). It refuses unless it is process 1 with a
//! vsock device, mounts the guest, and serves the host's one connection; its
//! death ends the microVM. It is built only into `guest.cpio` and never
//! installed on a host, and the runner links none of its crates.
//!
//! Its lines go to its error stream, which is the guest's serial console: the
//! runner reads that console and logs each line as `sandbox_console`.

use std::process::ExitCode;

use af_core::env::{ProcessEnv, log_level};
use af_guest_wire::GuestEntry;
use clap::Parser;
use tracing::level_filters::LevelFilter;

/// The level the agent logs at when its environment names none.
const DEFAULT_LEVEL: LevelFilter = LevelFilter::INFO;
/// Logged when the agent ends with a failure; the guest ends with it.
const EVENT_GUEST_FAILED: &str = "guest_failed";

/// The agent's command line: what the guest kernel hands `init`.
#[derive(Debug, Parser)]
#[command(name = "agentsfleet-guest", version, about)]
struct Cli {
    #[command(flatten)]
    entry: GuestEntry,
}

fn main() -> ExitCode {
    log_to_console();
    let cli = Cli::parse();
    match afg_entry::run(cli.entry) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            let event = EVENT_GUEST_FAILED;
            let error_code = failure.code().as_str();
            let reason = failure.told();
            tracing::error!(event, error_code, reason, "the guest agent stopped");
            ExitCode::FAILURE
        }
    }
}

/// Sends the agent's events to its error stream, the guest's console, at the
/// level its environment names. Starts no thread: the agent builds its inner
/// environment before any second thread exists.
fn log_to_console() {
    let subscriber = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(log_level(&ProcessEnv, DEFAULT_LEVEL))
        .finish();
    // Set once per process.
    let _already_set = tracing::subscriber::set_global_default(subscriber);
}
