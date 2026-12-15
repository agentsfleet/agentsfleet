//! Running one command inside a sandbox and reading what it said, and the
//! sandbox a trial builds and always destroys.

use std::time::Duration;

use af_guest_wire::Ending;
use afr_guest_client::{GuestAgent, Process, ProcessEvent, Spawn};
use libtest_mimic::Failed;

use crate::engine::{EgressPlan, Engine, Limits, Sandbox, SandboxSpec, fresh_sandbox_id};

/// How long one command may run before the trial calls it hung.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// What [`REACH_OUT`] prints when no connection could be opened.
pub const UNREACHABLE: &str = "unreachable";
/// Tries to open a connection outside loopback and prints whether it could.
pub const REACH_OUT: &str = "python3 -c 'import socket; \
     socket.create_connection((\"1.1.1.1\", 443), 3)' 2>/dev/null && echo reached || echo unreachable";
/// What the kernel says to a writer on a full disk.
pub const ENOSPC: &str = "No space left on device";
/// A workspace disk a limit trial fills past.
pub const SMALL_DISK: u64 = 64 * 1024 * 1024;
/// Memory a limit trial runs under.
pub const SMALL_MEMORY: u64 = 256 * 1024 * 1024;

/// Starts `sleep 600` in a session of its own, so only the sandbox's own
/// mechanism can end it, keeps its identifier in the workspace's
/// `.background`, where a later command finds it on whatever the sandbox
/// kept, and prints `started` once it leads that session: the guest agent ends
/// what is left in a command's group as its shell exits.
///
/// The process records its own identifier from inside the new session, so the
/// file names the session's leader whether or not `setsid` forked to make it;
/// `$!` would name the `setsid` that may have exited, and a wait on it could
/// outlast the command's deadline. `spawned` is printed before the wait, so a
/// start that never reports `started` shows whether its output arrived at all.
pub(super) const START_BACKGROUND: &str = "echo spawned; rm -f .background; \
     setsid sh -c 'echo $$ > .background; exec sleep 600' >/dev/null 2>&1 </dev/null & \
     until [ -s .background ] && kill -0 \"$(cat .background)\" 2>/dev/null; \
     do sleep 0.02; done; echo started";
/// What [`START_BACKGROUND`] prints once its process runs.
pub(super) const STARTED: &str = "started";
/// Prints `alive` while the process [`START_BACKGROUND`] started still runs,
/// by its command line, so a fresh environment reusing its number reads
/// `gone`; otherwise `gone`.
pub(super) const BACKGROUND_ALIVE: &str = "pid=$(cat .background); \
     { tr '\\0' ' ' < /proc/$pid/cmdline; } 2>/dev/null | grep -q '^sleep 600' && echo alive || echo gone";
/// What [`BACKGROUND_ALIVE`] prints for a process still running.
pub(super) const ALIVE: &str = "alive";
/// What it prints for one that is not.
pub(super) const GONE: &str = "gone";

/// What one command produced.
#[derive(Debug)]
pub struct Outcome {
    /// How it ended.
    pub ending: Ending,
    /// Everything it said, both streams in arrival order.
    pub output: String,
}

/// Runs `spawn` to its end and gathers its output.
///
/// # Errors
/// It could not start, hung, or ended without saying how.
pub async fn run(agent: &dyn GuestAgent, spawn: Spawn) -> Result<Outcome, Failed> {
    run_within(agent, spawn, COMMAND_TIMEOUT).await
}

/// Runs `spawn` to its end, calling it hung past `timeout`, and gathers its
/// output.
///
/// # Errors
/// It could not start, hung, or ended without saying how.
pub async fn run_within(
    agent: &dyn GuestAgent,
    spawn: Spawn,
    timeout: Duration,
) -> Result<Outcome, Failed> {
    let process = agent.spawn(&spawn).await?;
    let mut output = Vec::new();
    let gathered = tokio::time::timeout(
        timeout,
        process.ended(|_stream, data| output.extend_from_slice(&data)),
    )
    .await;
    let ending = gathered
        .map_err(|_elapsed| "the command hung".to_owned())?
        .ok_or_else(|| "the process ended without saying how".to_owned())?;
    Ok(Outcome {
        ending,
        output: String::from_utf8_lossy(&output).into_owned(),
    })
}

/// `sh -c script`.
#[must_use]
pub fn shell(script: &str) -> Spawn {
    Spawn::program("/bin/sh").arg("-c").arg(script)
}

/// Nothing when `holds`, otherwise a failure saying `why`.
///
/// # Errors
/// `holds` is false.
pub fn expect(holds: bool, why: impl Into<String>) -> Result<(), Failed> {
    if holds {
        Ok(())
    } else {
        Err(Failed::from(why.into()))
    }
}

/// What `script` printed in `sandbox`, trimmed.
pub(super) async fn said(sandbox: &dyn Sandbox, script: &str) -> Result<String, Failed> {
    Ok(run(sandbox.agent(), shell(script))
        .await?
        .output
        .trim()
        .to_owned())
}

/// A fresh sandbox under `limits`, as `engine` grants them, reaching nothing.
pub(super) async fn build(engine: &dyn Engine, limits: Limits) -> Result<Box<dyn Sandbox>, Failed> {
    let id = fresh_sandbox_id();
    Ok(engine
        .prepare(SandboxSpec::granted_by(engine, &id, limits)?)
        .await?)
}

/// A fresh sandbox with the default grant, held to `plan`.
pub(super) async fn build_reaching(
    engine: &dyn Engine,
    plan: EgressPlan<'_>,
) -> Result<Box<dyn Sandbox>, Failed> {
    let id = fresh_sandbox_id();
    let spec = SandboxSpec::granted_by(engine, &id, Limits::DEFAULT)?.with_egress(plan);
    Ok(engine.prepare(spec).await?)
}

/// What `body` found in `sandbox`, which is destroyed whatever it found: a
/// trial's failure is told before its teardown's.
pub(super) async fn within<T>(
    sandbox: Box<dyn Sandbox>,
    body: impl AsyncFnOnce(&dyn Sandbox) -> Result<T, Failed>,
) -> Result<T, Failed> {
    let found = body(&*sandbox).await;
    let destroyed = sandbox.destroy().await;
    let found = found?;
    destroyed?;
    Ok(found)
}

/// What `first` and then `second` printed, run in turn in one fresh sandbox
/// under `limits`: what a command does after another exhausted something is
/// only seen on the same sandbox.
pub(super) async fn in_sandbox_pair(
    engine: &dyn Engine,
    limits: Limits,
    [first, second]: [&str; 2],
) -> Result<(Outcome, Outcome), Failed> {
    within(build(engine, limits).await?, async |sandbox| {
        let first = run(sandbox.agent(), shell(first)).await?;
        let second = run(sandbox.agent(), shell(second)).await?;
        Ok((first, second))
    })
    .await
}

/// Starts the background process in `sandbox` as a detached daemon and waits
/// for its readiness line without waiting for the long-lived child inside its
/// per-process sub-cgroup to exit. Callers must hold the returned [`Process`]
/// for as long as the background process is expected to stay alive.
pub(super) async fn start_background(sandbox: &dyn Sandbox) -> Result<Process, Failed> {
    let mut process = sandbox
        .agent()
        .spawn(&shell(START_BACKGROUND).daemon())
        .await?;
    let mut output = Vec::new();
    let ready = tokio::time::timeout(COMMAND_TIMEOUT, async {
        while let Some(event) = process.events.recv().await {
            match event {
                ProcessEvent::Output { data, .. } => {
                    output.extend_from_slice(&data);
                    if String::from_utf8_lossy(&output)
                        .lines()
                        .any(|line| line.trim() == STARTED)
                    {
                        return Ok::<_, Failed>(());
                    }
                }
                ProcessEvent::Omitted { .. } => {}
                ProcessEvent::Ended { .. } => break,
            }
        }
        let printed = String::from_utf8_lossy(&output).trim().to_owned();
        expect(
            printed.lines().any(|line| line.trim() == STARTED),
            format!("the background process starts, got {printed:?}"),
        )
    })
    .await;
    ready.map_err(|_elapsed| {
        let printed = String::from_utf8_lossy(&output).trim().to_owned();
        Failed::from(format!("the command hung, having printed {printed:?}"))
    })??;
    Ok(process)
}
