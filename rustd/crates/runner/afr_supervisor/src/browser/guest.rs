//! Chromium's launch and the connection it announces on its own stdout.

use af_guest_wire::{BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER, Ending, Stream};
use afr_guest_client::{GuestAgent, Process, ProcessEvent, Spawn};
use guffbolt::tools::Refusal;

use super::{peer::Peer, unavailable};

/// Maximum bytes read while waiting for Chromium's `DevTools` announcement line.
const READY_LINE_MAX_BYTES: usize = 4096;

pub(super) async fn spawn(agent: &dyn GuestAgent) -> Result<Process, Refusal> {
    let command = Spawn::program("/usr/bin/python3").args([
        "-I",
        "-c",
        include_str!("launch.py"),
        BROWSER_EXECUTABLE,
        BROWSER_SANDBOX_HELPER,
    ]);
    agent.spawn(&command).await.map_err(|error| {
        tracing::debug!(
            code = error.code().as_str(),
            "could not launch Chromium in its sandbox"
        );
        unavailable("The browser could not start in this sandbox.")
    })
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
    let stream = agent.dial_port(port).await.map_err(|error| {
        tracing::debug!(error_kind = ?error.kind(), "could not reach guest DevTools port");
        ConnectFailure::Running(unavailable("The browser connection did not open."))
    })?;
    Peer::connect(stream, resource)
        .await
        .map_err(ConnectFailure::Running)
}

async fn address(process: &mut Process) -> Result<(u32, String), ConnectFailure> {
    let closed = || unavailable("The browser closed before it was ready.");
    let mut ready = Vec::new();
    while let Some(event) = process.events.recv().await {
        match event {
            ProcessEvent::Output {
                stream: Stream::Stdout,
                data,
            } => {
                if ready.len().saturating_add(data.len()) > READY_LINE_MAX_BYTES {
                    return Err(ConnectFailure::Running(closed()));
                }
                ready.extend_from_slice(&data);
                if let Some(first_line) = ready.split(|&b| b == b'\n').next()
                    && ready.contains(&b'\n')
                {
                    let line = std::str::from_utf8(first_line)
                        .ok()
                        .ok_or_else(|| ConnectFailure::Running(closed()))?;
                    let (port, path) = line
                        .trim_end()
                        .split_once(' ')
                        .ok_or_else(|| ConnectFailure::Running(closed()))?;
                    let port = port
                        .parse()
                        .ok()
                        .ok_or_else(|| ConnectFailure::Running(closed()))?;
                    return Ok((port, path.to_owned()));
                }
            }
            ProcessEvent::Output { .. } => {}
            // `Ending::Interrupted` is synthesized on link loss or missing wait
            // status without guest confirmation that the browser exited; keep
            // the handle so `close()` refuses final capture.
            ProcessEvent::Omitted { .. }
            | ProcessEvent::Ended {
                ending: Ending::Interrupted,
                ..
            } => return Err(ConnectFailure::Running(closed())),
            ProcessEvent::Ended { .. } => return Err(ConnectFailure::Exited(closed())),
        }
    }
    Err(ConnectFailure::Running(closed()))
}
