//! The process calls: one started, its input queued, and its end begun.

use std::sync::Arc;

use bytes::Bytes;
use jsonrpsee_types::Id;
use tokio::sync::mpsc::error::TrySendError;
use tokio::task::JoinError;
use tokio_util::sync::CancellationToken;

use super::{EVENT_INPUT_CLOSED, Running, Session, Thawing};
use crate::server::launch::{Hold, Plan};
use crate::server::process::ProcessRun;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::{SpawnParams, SpawnResult};

impl Session {
    /// Starts a process: its answer is queued before its first output can be.
    /// A leaf whose thaw is owed is thawed first, off the runtime's threads:
    /// a process placed in it would stop before it execs.
    pub(super) fn spawn(&mut self, id: Id<'static>, params: Result<SpawnParams<'static>>) {
        if self.placement.hold() == Hold::Owed {
            let placement = Arc::clone(&self.placement);
            self.thawing
                .spawn_blocking(move || (id, params, placement.thaw()));
            return;
        }
        self.start(id, params);
    }

    /// Starts the spawn a thaw went before, or answers why the thaw failed.
    /// A panic aborts the process in the release profile, and PID 1 then
    /// powers the VM off, so only a build that unwinds reaches the `Err`,
    /// where the thaw answers nothing, as any call that panicked does.
    pub(super) fn thawed(&mut self, joined: std::result::Result<Thawing, JoinError>) {
        match joined {
            Ok((id, params, Ok(()))) => self.start(id, params),
            Ok((id, _params, Err(failure))) => self.answer::<SpawnResult>(id, Err(failure)),
            Err(_panicked) => {}
        }
    }

    fn start(&mut self, id: Id<'static>, params: Result<SpawnParams<'static>>) {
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
