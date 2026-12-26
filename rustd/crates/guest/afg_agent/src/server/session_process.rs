//! The process calls: start, input, kill, list, and status.

use std::time::Instant;

use af_core::clock::saturating_millis;
use af_guest_wire::Ending;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::{
    ProcessInfo, ProcessListResult, ProcessState, ProcessStatusResult, SpawnParams, SpawnResult,
};
use bytes::Bytes;
use jsonrpsee_types::Id;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{EVENT_INPUT_CLOSED, Session};
use crate::server::launch::Plan;
use crate::server::process::ProcessRun;

/// Maximum exited process records retained per session for status inspection.
// limit: TL05
const FINISHED_HISTORY_MAX: usize = 256;

/// The session's hold on one running process; dropping it cancels `stop`.
pub(super) struct Running {
    pub(super) input: mpsc::Sender<Bytes>,
    pub(super) stop: CancellationToken,
    pub(super) daemon: bool,
    pub(super) cgroup: Option<String>,
    pub(super) started_at: Instant,
    _stops_when_dropped: DropGuard,
}

impl Running {
    pub(super) fn new(
        input: mpsc::Sender<Bytes>,
        stop: CancellationToken,
        daemon: bool,
        cgroup: Option<String>,
    ) -> Self {
        Self {
            input,
            _stops_when_dropped: stop.clone().drop_guard(),
            stop,
            daemon,
            cgroup,
            started_at: Instant::now(),
        }
    }
}

/// Completed process metadata retained for `process/status` and `process/list`.
pub(super) struct Finished {
    pub(super) daemon: bool,
    pub(super) cgroup: Option<String>,
    pub(super) elapsed_ms: u64,
    pub(super) exit_code: Option<i32>,
}

impl Session {
    /// Starts a process: its answer is queued before its first output can be.
    /// A leaf held for a freeze refuses it, until a thaw succeeds.
    pub(super) fn spawn(&mut self, id: Id<'static>, params: Result<SpawnParams<'static>>) {
        let process = self.next_process;
        let started = params
            .and_then(|spawn| Plan::new(spawn, &self.workspace))
            .map(|plan| plan.inside(self.inner.clone()))
            .and_then(|plan| {
                let daemon = plan.daemon();
                ProcessRun::start(process, &plan, &self.placement)
                    .map(|(run, input)| (run, input, daemon))
            });
        match started {
            Ok((run, input, daemon)) => {
                self.next_process += 1;
                let cgroup = run.cgroup_name();
                self.answer(
                    id,
                    Ok(SpawnResult {
                        process_id: process,
                    }),
                );
                let stop = CancellationToken::new();
                self.processes
                    .insert(process, Running::new(input, stop.clone(), daemon, cgroup));
                self.running
                    .spawn(run.drive(process, stop, self.output.clone()));
            }
            Err(failure) => self.answer::<SpawnResult>(id, Err(failure)),
        }
    }

    /// Queues bytes for a process's input without waiting on it: answered
    /// once queued, refused when the queue is full or the input closed.
    pub(super) fn write(&self, process: u64, data: Bytes) -> Result<()> {
        self.live(process)?
            .input
            .try_send(data)
            .map_err(|refused| match refused {
                TrySendError::Full(_) => error::input_backlog_full(),
                TrySendError::Closed(_) => {
                    let event = EVENT_INPUT_CLOSED;
                    tracing::debug!(event, process_id = process, "a process's input is closed");
                    error::input_closed()
                }
            })
    }

    /// Starts stopping a process; acknowledged as soon as stopping begins.
    pub(super) fn kill(&self, process: u64) -> Result<()> {
        self.live(process).map(|running| running.stop.cancel())
    }

    /// Lists running and recently exited processes in ascending `process_id` order.
    pub(super) fn list_processes(&self) -> ProcessListResult {
        let mut processes: Vec<ProcessInfo> = self
            .processes
            .iter()
            .map(|(&process_id, running)| ProcessInfo {
                process_id,
                cgroup: running.cgroup.clone(),
                daemon: running.daemon,
                status: ProcessState::Running,
                elapsed_ms: saturating_millis(running.started_at.elapsed()),
                exit_code: None,
            })
            .chain(
                self.finished
                    .iter()
                    .map(|(&process_id, ended)| ProcessInfo {
                        process_id,
                        cgroup: ended.cgroup.clone(),
                        daemon: ended.daemon,
                        status: ProcessState::Exited,
                        elapsed_ms: ended.elapsed_ms,
                        exit_code: ended.exit_code,
                    }),
            )
            .collect();
        processes.sort_unstable_by_key(|item| item.process_id);
        ProcessListResult { processes }
    }

    /// Returns current status for one running or recently exited process.
    pub(super) fn process_status(&self, process_id: u64) -> Result<ProcessStatusResult> {
        if let Some(running) = self.processes.get(&process_id) {
            return Ok(ProcessStatusResult {
                process_id,
                status: ProcessState::Running,
                exit_code: None,
                elapsed_ms: saturating_millis(running.started_at.elapsed()),
                daemon: running.daemon,
                cgroup: running.cgroup.clone(),
            });
        }
        if let Some(ended) = self.finished.get(&process_id) {
            return Ok(ProcessStatusResult {
                process_id,
                status: ProcessState::Exited,
                exit_code: ended.exit_code,
                elapsed_ms: ended.elapsed_ms,
                daemon: ended.daemon,
                cgroup: ended.cgroup.clone(),
            });
        }
        Err(error::unknown_process())
    }

    /// Reaps any process tasks that have already completed without waiting.
    pub(super) fn reap_finished(&mut self) {
        while let Some(ended) = self.running.try_join_next() {
            if let Ok((process, ending)) = ended {
                self.record_finished(process, ending);
            }
        }
    }

    /// Moves a completed process from `processes` into bounded `finished` history.
    pub(super) fn record_finished(&mut self, process: u64, ending: Ending) {
        if let Some(running) = self.processes.remove(&process) {
            if self.finished.len() >= FINISHED_HISTORY_MAX
                && let Some(&oldest) = self.finished.keys().next()
            {
                self.finished.remove(&oldest);
            }
            self.finished.insert(
                process,
                Finished {
                    daemon: running.daemon,
                    cgroup: running.cgroup,
                    elapsed_ms: saturating_millis(running.started_at.elapsed()),
                    exit_code: match ending {
                        Ending::Exited(code) => Some(code),
                        Ending::Signaled(_)
                        | Ending::TimedOut
                        | Ending::OutOfMemory
                        | Ending::Interrupted => None,
                    },
                },
            );
        }
    }

    /// A process still taking calls: neither stopping nor ended.
    fn live(&self, process: u64) -> Result<&Running> {
        self.processes
            .get(&process)
            .filter(|running| !running.stop.is_cancelled())
            .ok_or_else(error::unknown_process)
    }
}
