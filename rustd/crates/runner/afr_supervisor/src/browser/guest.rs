//! Chromium in the run's sandbox: its launch, the address it prints and the
//! profile folder it leaves behind.

use af_core::error_code::INTERNAL_OPERATION_FAILED;
use af_guest_wire::timing::CALL_DEADLINE;
use af_guest_wire::{BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER, Ending, Stream};
use afr_guest_client::{GuestAgent, Process, ProcessEvent, Spawn};
use guffbolt::tools::Refusal;
use tracing::field::debug;

use super::{peer::Peer, unavailable};

/// What Chromium prints on standard error once its `DevTools` server listens,
/// before the port and the path that open it.
const ANNOUNCEMENT: &str = "DevTools listening on ws://127.0.0.1:";
/// Where profiles are kept: in the sandbox's memory, never in the workspace.
const PROFILES: &str = "/dev/shm";

/// A Chromium the guest started, and the profile folder only it uses.
#[derive(Debug)]
pub(super) struct Launched {
    pub(super) process: Process,
    pub(super) profile: String,
}

/// The profile folder of the `launch`th browser of run `run_id`.
pub(super) fn profile(run_id: &str, launch: u32) -> String {
    format!("{PROFILES}/chromium-{run_id}-{launch}")
}

/// Starts Chromium with its data in `profile`, a folder it makes itself.
pub(super) async fn spawn(agent: &dyn GuestAgent, profile: String) -> Result<Launched, Refusal> {
    let command = Spawn::program(BROWSER_EXECUTABLE)
        .args([
            "--headless",
            "--disable-gpu",
            "--no-first-run",
            "--disable-background-networking",
            "--disable-quic",
            "--no-proxy-server",
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=0",
        ])
        .arg(format!("--user-data-dir={profile}"))
        .arg("about:blank")
        .env("HOME", profile.as_str())
        .env("CHROME_DEVEL_SANDBOX", BROWSER_SANDBOX_HELPER);
    let process = agent.spawn(&command).await.map_err(|error| {
        tracing::debug!(
            code = error.code().as_str(),
            "could not launch Chromium in its sandbox"
        );
        unavailable("The browser could not start in this sandbox.")
    })?;
    Ok(Launched { process, profile })
}

/// Removes the `profile` folder of a browser that has ended.
///
/// Only after its [`ProcessEvent::Ended`], which the guest sends once every
/// process of the browser is gone: one still writing would bring the folder
/// back. A folder that stays costs the sandbox memory and nothing else.
pub(super) async fn remove(agent: &dyn GuestAgent, profile: &str) {
    let command = Spawn::program("rm")
        .args(["-rf", "--", profile])
        .timeout(CALL_DEADLINE);
    let (ending, refused) = match agent.spawn(&command).await {
        Ok(process) => (process.ended(|_stream, _said| {}).await, None),
        Err(refused) => (None, Some(refused.wire_message())),
    };
    if ending == Some(Ending::Exited(0)) {
        return;
    }
    let error_code = INTERNAL_OPERATION_FAILED.as_str();
    let (reason, ending) = (refused.as_ref().map(debug), ending.as_ref().map(debug));
    let event = "browser_profile_remove_failed";
    tracing::warn!(event, error_code, reason, ending);
}

/// How connecting to a freshly spawned guest browser can fail.
#[derive(Debug)]
pub(super) enum ConnectFailure {
    /// The refusal to hand the model; the guest has not confirmed process exit.
    Running(Refusal),
    /// The refusal to hand the model; the guest already delivered `ProcessEvent::Ended`.
    Exited(Refusal),
}

pub(super) async fn connect(
    agent: &dyn GuestAgent,
    process: &mut Process,
) -> Result<Peer, ConnectFailure> {
    let (port, resource) = address(process).await?;
    let stream = agent.dial_loopback(port).await.map_err(|error| {
        tracing::debug!(error_kind = ?error.kind(), "could not reach guest DevTools port");
        ConnectFailure::Running(unavailable("The browser connection did not open."))
    })?;
    Peer::connect(stream, resource)
        .await
        .map_err(ConnectFailure::Running)
}

/// Reads Chromium's standard error until the line that names its address,
/// however much it prints before; the caller bounds the wait.
async fn address(process: &mut Process) -> Result<(u16, String), ConnectFailure> {
    let closed = || unavailable("The browser closed before it was ready.");
    let mut unfinished = Vec::new();
    while let Some(event) = process.events.recv().await {
        match event {
            ProcessEvent::Output {
                stream: Stream::Stderr,
                data,
            } => {
                unfinished.extend_from_slice(&data);
                while let Some(end) = unfinished.iter().position(|&byte| byte == b'\n') {
                    let line: Vec<u8> = unfinished.drain(..=end).collect();
                    if let Some(address) = announced(&line) {
                        return Ok(address);
                    }
                }
            }
            ProcessEvent::Output { .. } => {}
            // What was dropped may be the rest of this line, not of the next.
            ProcessEvent::Omitted { .. } => unfinished.clear(),
            // `Ending::Interrupted` is synthesized on link loss or missing wait
            // status without guest confirmation that the browser exited; keep
            // the handle so `close()` refuses final capture.
            ProcessEvent::Ended {
                ending: Ending::Interrupted,
                ..
            } => break,
            ProcessEvent::Ended { .. } => return Err(ConnectFailure::Exited(closed())),
        }
    }
    Err(ConnectFailure::Running(closed()))
}

/// The port and path `line` announces, when it is Chromium's announcement.
pub(super) fn announced(line: &[u8]) -> Option<(u16, String)> {
    let line = std::str::from_utf8(line).ok()?.trim_end();
    let (port, path) = line.strip_prefix(ANNOUNCEMENT)?.split_once('/')?;
    Some((port.parse().ok()?, format!("/{path}")))
}
