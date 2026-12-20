//! Process-group signaling, sub-cgroup teardown, and wire notification helpers.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use af_guest_wire::protocol::{NOTIFY_OUTPUT, OutputParams, line};
use af_guest_wire::timing::KILL_GRACE;
use af_guest_wire::{Chunk, Ending};
use bytes::Bytes;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{Forwarded, forward_unless};
use crate::server::launch::{Exit, ProcessPlacement};

/// A process ended with a status, and its last output was sent.
pub(super) const EVENT_PROCESS_COMPLETED: &str = "agent_process_completed";
/// A process ended but how could not be learned.
pub(super) const EVENT_PROCESS_FAILED: &str = "agent_process_failed";
/// A signal found no process group, usually because it had already ended.
pub(super) const EVENT_SIGNAL_MISSED: &str = "agent_signal_missed";
/// Poll interval while waiting for detached sub-cgroup descendants to drain.
const SUBCGROUP_POLL: Duration = Duration::from_millis(25);
/// A sub-cgroup kill or removal failed during process teardown.
const EVENT_SUBCGROUP_CLEANUP_FAILED: &str = "agent_subcgroup_cleanup_failed";

/// A process's group, named by its leader, and the number the session knows
/// the process by.
pub(super) struct Group {
    pub(super) process: u64,
    pub(super) pid: Pid,
}

impl Group {
    /// TERM to the group, a grace, then KILL to the group.
    pub(super) async fn stop(&self, exit: &mut Exit) -> Ending {
        self.signal(Signal::TERM);
        match tokio::time::timeout(KILL_GRACE, &mut *exit).await {
            Ok(ending) => ending,
            Err(_elapsed) => {
                self.signal(Signal::KILL);
                exit.await
            }
        }
    }

    /// Signals the whole group; a group already gone is expected.
    pub(super) fn signal(&self, signal: Signal) {
        if let Err(errno) = kill_process_group(self.pid, signal) {
            let event = EVENT_SIGNAL_MISSED;
            let (process_id, reason, message) = (
                &self.process,
                &errno,
                format_args!("a signal found no process group"),
            );
            tracing::debug!(message, event, process_id, %reason);
        }
    }
}

/// If detached descendants outlived the group leader inside `proc-<seq>`, keep
/// draining live output and waiting until the sub-cgroup drains, `stop`
/// cancels, or `deadline` fires.
#[expect(
    clippy::too_many_arguments,
    reason = "shares the active drive loop streams and cancellation handles without extra allocation"
)]
pub(super) async fn wait_subcgroup_or_stop(
    proc_placement: &Arc<dyn ProcessPlacement>,
    process: u64,
    output: &mut mpsc::Receiver<Chunk>,
    lines: &mpsc::Sender<Bytes>,
    unsent: &mut Option<Chunk>,
    stop: &CancellationToken,
    mut deadline: Pin<&mut impl Future<Output = ()>>,
    leader_ending: Ending,
) -> Ending {
    let mut poll = tokio::time::interval(SUBCGROUP_POLL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let handle = Arc::clone(proc_placement);
        let populated = tokio::task::spawn_blocking(move || handle.is_populated())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false);
        if !populated {
            return leader_ending;
        }
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ending::Signaled(Signal::KILL.as_raw()),
            () = &mut deadline => return Ending::TimedOut,
            Some(chunk) = output.recv() => {
                match forward_unless(lines, process, chunk, stop, deadline.as_mut()).await {
                    Forwarded::Sent => {}
                    Forwarded::Stopped(chunk) => {
                        *unsent = Some(chunk);
                        return Ending::Signaled(Signal::KILL.as_raw());
                    }
                    Forwarded::TimedOut(chunk) => {
                        *unsent = Some(chunk);
                        return Ending::TimedOut;
                    }
                }
            }
            _ = poll.tick() => {}
        }
    }
}

/// Runs `cgroup.kill` + `populated 0` wait + `rmdir` off the async runtime thread.
pub(super) async fn kill_subcgroup(process_id: u64, proc_placement: &Arc<dyn ProcessPlacement>) {
    if proc_placement.cgroup_name().is_none() {
        return;
    }
    let handle = Arc::clone(proc_placement);
    if let Ok(Err(reason)) = tokio::task::spawn_blocking(move || handle.kill_and_remove()).await {
        let event = EVENT_SUBCGROUP_CLEANUP_FAILED;
        let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
        tracing::warn!(event, error_code, process_id, %reason);
    }
}

/// Logs how a process ended: completed with a status, or failed without one.
pub(super) fn report(process: u64, ending: Ending) {
    if ending == Ending::Interrupted {
        let event = EVENT_PROCESS_FAILED;
        let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
        let (process_id, message) = (
            &process,
            format_args!("how a process ended could not be learned"),
        );
        tracing::warn!(message, event, error_code, process_id);
    } else {
        let event = EVENT_PROCESS_COMPLETED;
        let (ending, code) = (ending.kind(), ending.code());
        tracing::debug!(event, process_id = process, ending, code, "a process ended");
    }
}

/// Resolves once `limit` elapses, or never.
pub(super) async fn deadline(limit: Option<Duration>) {
    match limit {
        Some(limit) => tokio::time::sleep(limit).await,
        None => std::future::pending().await,
    }
}

/// The `process/output` line for one chunk.
pub(super) fn output_line(process: u64, chunk: Chunk) -> Bytes {
    let output = OutputParams {
        process_id: process,
        stream: chunk.stream,
        data: chunk.data,
    };
    line(&notification(NOTIFY_OUTPUT, output))
}

/// A notification envelope.
pub(super) fn notification<T>(
    method: &'static str,
    params: T,
) -> jsonrpsee_types::Notification<'static, T> {
    jsonrpsee_types::Notification::new(method.into(), params)
}
