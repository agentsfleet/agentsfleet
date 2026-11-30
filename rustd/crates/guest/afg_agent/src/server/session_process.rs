//! The process calls: one started, its input queued, and its end begun.

use bytes::Bytes;
use jsonrpsee_types::Id;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;

use super::{EVENT_INPUT_CLOSED, Running, Session};
use crate::server::launch::Plan;
use crate::server::process::ProcessRun;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::{SpawnParams, SpawnResult};

impl Session {
    /// Starts a process: its answer is queued before its first output can be.
    /// A leaf held for a freeze refuses it, until a thaw succeeds.
    pub(super) fn spawn(&mut self, id: Id<'static>, params: Result<SpawnParams<'static>>) {
        let started = params
            .and_then(|spawn| Plan::new(spawn, &self.workspace))
            .map(|plan| plan.inside(self.inner.clone()))
            .and_then(|plan| ProcessRun::start(&plan, &self.placement));
        match started {
            Ok((run, input)) => {
                let process = self.next_process;
                self.next_process += 1;
                self.answer(
                    id,
                    Ok(SpawnResult {
                        process_id: process,
                    }),
                );
                let stop = CancellationToken::new();
                self.processes
                    .insert(process, Running::new(input, stop.clone()));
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

    /// A process still taking calls: neither stopping nor ended.
    fn live(&self, process: u64) -> Result<&Running> {
        self.processes
            .get(&process)
            .filter(|running| !running.stop.is_cancelled())
            .ok_or_else(error::unknown_process)
    }
}
