//! Chromium's launch and the connection it announces on its own stdout.

use af_guest_wire::{BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER, Stream};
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

pub(super) async fn connect(
    agent: &dyn GuestAgent,
    process: &mut Process,
) -> Result<Peer, Refusal> {
    let (port, resource) = address(process).await?;
    let stream = agent.dial_port(port).await.map_err(|error| {
        tracing::debug!(error_kind = ?error.kind(), "could not reach guest DevTools port");
        unavailable("The browser connection did not open.")
    })?;
    Peer::connect(stream, resource).await
}

async fn address(process: &mut Process) -> Result<(u32, String), Refusal> {
    let closed = || unavailable("The browser closed before it was ready.");
    let mut ready = Vec::new();
    while let Some(event) = process.events.recv().await {
        match event {
            ProcessEvent::Output {
                stream: Stream::Stdout,
                data,
            } => {
                if ready.len().saturating_add(data.len()) > READY_LINE_MAX_BYTES {
                    return Err(closed());
                }
                ready.extend_from_slice(&data);
                if let Some(first_line) = ready.split(|&b| b == b'\n').next()
                    && ready.contains(&b'\n')
                {
                    let line = std::str::from_utf8(first_line).ok().ok_or_else(closed)?;
                    let (port, path) = line.trim_end().split_once(' ').ok_or_else(closed)?;
                    let port = port.parse().ok().ok_or_else(closed)?;
                    return Ok((port, path.to_owned()));
                }
            }
            ProcessEvent::Output { .. } => {}
            ProcessEvent::Omitted { .. } | ProcessEvent::Ended { .. } => return Err(closed()),
        }
    }
    Err(closed())
}
