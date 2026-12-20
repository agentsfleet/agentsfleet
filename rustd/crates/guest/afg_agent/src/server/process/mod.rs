//! One process, from start to its single `process/exited`.
//!
//! The task that drives a process owns everything about it — its exit and its
//! output channel — and is reached only through its stop token; its input
//! goes straight from the session to the launcher's writer. Every byte of
//! output is forwarded, as it arrives; the supervisor's side bounds what its
//! reader has not read. The one thing it waits on is the connection's
//! bounded output queue, when a process writes faster than the supervisor
//! reads: the process then waits on its own full pipe. Once the leader ends,
//! what it left is drained, bounded by a grace waiting on the pipe and a
//! byte cap. When the token is cancelled, by a
//! kill or because the session ended, the process is stopped the same way.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use rustix::process::Signal;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

mod group;

#[cfg(test)]
use self::group::{EVENT_PROCESS_COMPLETED, EVENT_PROCESS_FAILED, EVENT_SIGNAL_MISSED};
use self::group::{
    Group, deadline, kill_subcgroup, notification, output_line, report, wait_subcgroup_or_stop,
};
use super::launch::{
    OUTPUT_BACKLOG, Placement, Plan, ProcessPlacement, Spawned, launch, prepare_process,
};
use af_guest_wire::Chunk;
use af_guest_wire::Ending;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{ExitedParams, NOTIFY_EXITED, READ_CHUNK_BYTES, line};
use af_guest_wire::timing::DRAIN_GRACE;

/// The most output forwarded once the leader has ended: twice what the
/// reader's backlog holds, room for that and a pipe's buffer. Past it, a
/// descendant outside the group that keeps writing is not forwarded.
/// Kept: a descendant writing forever would otherwise keep the exit from ever being reported.
const DRAIN_BYTES_MAX: usize = 2 * OUTPUT_BACKLOG * READ_CHUNK_BYTES;
/// Writes that may wait for a process to read its input; past this a write
/// is refused rather than held.
pub(crate) const INPUT_BACKLOG: usize = 16;
/// A process started.
const EVENT_PROCESS_STARTED: &str = "agent_process_started";
/// Output was still open past the drain grace and was left behind.
const EVENT_OUTPUT_ABANDONED: &str = "agent_output_abandoned";

/// A started process, when its guest agent stops waiting for it, and where it
/// was placed, which says what its ending means.
pub(super) struct ProcessRun {
    spawned: Spawned,
    timeout: Option<Duration>,
    placement: Arc<dyn Placement>,
    proc_placement: Arc<dyn ProcessPlacement>,
}

impl ProcessRun {
    /// Starts what `plan` describes under `process_id`, placed by `placement`,
    /// and answers with where its input goes.
    pub(super) fn start(
        process_id: u64,
        plan: &Plan,
        placement: &Arc<dyn Placement>,
    ) -> Result<(Self, mpsc::Sender<Bytes>)> {
        let proc_placement = prepare_process(placement, process_id, plan.daemon())?;
        let (input, queued) = mpsc::channel(INPUT_BACKLOG);
        let spawned = launch(plan, &proc_placement, queued)?;
        let run = Self {
            spawned,
            timeout: plan.time_limit(),
            placement: Arc::clone(placement),
            proc_placement,
        };
        Ok((run, input))
    }

    /// Sub-cgroup directory name (`proc-<id>`) when isolated.
    pub(super) fn cgroup_name(&self) -> Option<String> {
        self.proc_placement.cgroup_name().map(str::to_owned)
    }

    /// Forwards output to `lines`, enforces the timeout, stops the process
    /// when `stop` is cancelled, and sends the one `process/exited` after the
    /// last output; answers with the process's number and ending.
    pub(super) async fn drive(
        self,
        process: u64,
        stop: CancellationToken,
        lines: mpsc::Sender<Bytes>,
    ) -> (u64, Ending) {
        let Spawned {
            pid,
            mut exit,
            mut output,
            tasks,
        } = self.spawned;
        let group = Group { process, pid };
        let event = EVENT_PROCESS_STARTED;
        tracing::debug!(event, process_id = process, "a process started");
        let deadline = deadline(self.timeout);
        tokio::pin!(deadline);
        let mut unsent = None;
        let mut leader_exited = false;
        let ending = loop {
            tokio::select! {
                Some(chunk) = output.recv() => {
                    match forward_unless(&lines, process, chunk, &stop, deadline.as_mut()).await {
                        Forwarded::Sent => {}
                        Forwarded::Stopped(chunk) => {
                            unsent = Some(chunk);
                            break group.stop(&mut exit).await;
                        }
                        Forwarded::TimedOut(chunk) => {
                            unsent = Some(chunk);
                            group.stop(&mut exit).await;
                            break Ending::TimedOut;
                        }
                    }
                }
                () = stop.cancelled() => break group.stop(&mut exit).await,
                () = &mut deadline => {
                    group.stop(&mut exit).await;
                    break Ending::TimedOut;
                }
                // Only an ending the process came to by itself is judged: a
                // kill the guest agent sent is the guest agent's, whatever else the
                // leaf saw meanwhile.
                ending = &mut exit => {
                    leader_exited = true;
                    break self.placement.judge(ending);
                }
            }
        };
        let ending = if leader_exited && self.proc_placement.cgroup_name().is_some() {
            wait_subcgroup_or_stop(
                &self.proc_placement,
                process,
                &mut output,
                &lines,
                &mut unsent,
                &stop,
                deadline.as_mut(),
                ending,
            )
            .await
        } else {
            ending
        };
        // Ended, so a write or a kill from here on finds no process — before
        // the supervisor can hear that it ended and ask.
        stop.cancel();
        // When isolated in a per-process sub-cgroup, `cgroup.kill` ends
        // detached `setsid` grandchildren and removes `proc-<seq>` with zero
        // PID-reuse risk; fall back to process-group `SIGKILL` only without one.
        if self.proc_placement.cgroup_name().is_none() {
            group.signal(Signal::KILL);
        }
        kill_subcgroup(process, &self.proc_placement).await;
        finish_process(process, ending, &mut output, &lines, unsent, tasks).await;
        (process, ending)
    }
}

/// Drains remaining output, drops launcher tasks, emits `process/exited`, and logs completion.
async fn finish_process(
    process: u64,
    ending: Ending,
    output: &mut mpsc::Receiver<Chunk>,
    lines: &mpsc::Sender<Bytes>,
    unsent: Option<Chunk>,
    tasks: Vec<tokio_util::task::AbortOnDropHandle<()>>,
) {
    let output_abandoned = !drain(output, lines, process, unsent).await;
    if output_abandoned {
        let event = EVENT_OUTPUT_ABANDONED;
        let (process_id, message) = (
            &process,
            format_args!("output still open past the drain's grace or its cap"),
        );
        tracing::debug!(message, event, process_id);
    }
    drop(tasks);
    let exited = ExitedParams {
        process_id: process,
        ending,
        output_abandoned,
    };
    let _writer_gone = lines.send(line(&notification(NOTIFY_EXITED, exited))).await;
    report(process, ending);
}

/// Forwards `unsent`, the chunk a stop or a deadline caught the driver
/// holding, then what is left in `output` once the leader has ended, until it
/// closes; `false` when it was given up on, past the grace spent waiting on
/// the pipe or past the byte cap.
async fn drain(
    output: &mut mpsc::Receiver<Chunk>,
    lines: &mpsc::Sender<Bytes>,
    process: u64,
    unsent: Option<Chunk>,
) -> bool {
    let mut grace = DRAIN_GRACE;
    let mut forwarded = 0;
    if let Some(chunk) = unsent {
        forwarded += chunk.data.len();
        forward(lines, process, chunk).await;
    }
    while forwarded < DRAIN_BYTES_MAX {
        let waiting = Instant::now();
        let Ok(next) = tokio::time::timeout(grace, output.recv()).await else {
            return false;
        };
        let Some(chunk) = next else {
            return true;
        };
        grace = grace.saturating_sub(waiting.elapsed());
        forwarded += chunk.data.len();
        forward(lines, process, chunk).await;
    }
    false
}

/// Hands one chunk to the writer, waiting while it is behind. A writer that
/// has ended means the supervisor is gone, and there is no one left to tell.
async fn forward(lines: &mpsc::Sender<Bytes>, process: u64, chunk: Chunk) {
    let _writer_gone = lines.send(output_line(process, chunk)).await;
}

/// What became of a chunk handed to the writer while a stop or a deadline
/// could land.
pub(super) enum Forwarded {
    /// The writer took it, or has ended.
    Sent,
    /// A stop landed first; the chunk is handed back for the drain.
    Stopped(Chunk),
    /// The deadline landed first; the chunk is handed back for the drain.
    TimedOut(Chunk),
}

/// Hands one chunk to the writer unless `stop` or `deadline` fires while the
/// writer is behind: a kill or a timeout lands while the supervisor is not
/// reading, and the chunk goes to the drain instead of being lost. The slot is
/// reserved before the line is built, so a race lost keeps the chunk whole.
pub(super) async fn forward_unless(
    lines: &mpsc::Sender<Bytes>,
    process: u64,
    chunk: Chunk,
    stop: &CancellationToken,
    deadline: Pin<&mut impl Future<Output = ()>>,
) -> Forwarded {
    tokio::select! {
        permit = lines.reserve() => {
            if let Ok(permit) = permit {
                permit.send(output_line(process, chunk));
            }
            Forwarded::Sent
        }
        () = stop.cancelled() => Forwarded::Stopped(chunk),
        () = deadline => Forwarded::TimedOut(chunk),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod writer_behind_tests;
