//! A guest agent whose processes are scripted, for the suites that prove the
//! sandbox-side handlers and a run's end without a sandbox.
//!
//! Each spawn runs the next script on fresh events and records what it was
//! asked. A script that stays open keeps its feed, so its process runs
//! until the suite ends it or a kill does; one that echoes answers each write
//! with the same bytes, as `cat` does. Like the real guest agent, it refuses a
//! write or a kill naming a process it does not hold.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_guest_wire::{Ending, Stream};
use afr_guest_client::{Events, Feed, GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;

/// The signal a kill ends a scripted process with.
const KILLED: i32 = 9;
/// What a spawn past the last script fails with.
const NO_SCRIPT: &str = "no scripted process left";
/// What a write a process refuses for no reason of its own fails with.
const WRITE_REFUSED: &str = "the write was refused";

/// One scripted process: what it prints, and what happens after.
#[derive(Debug)]
pub struct ScriptedProcess {
    output: Option<Bytes>,
    stream: Stream,
    then: Then,
}

/// What a scripted process does once it has printed.
#[derive(Debug)]
enum Then {
    /// Ends as this, its output still open when the drain gave it up when
    /// `abandoned`.
    Ends { ending: Ending, abandoned: bool },
    /// Runs until the suite ends it or a kill does, answering writes as
    /// `on_write` says.
    StaysOpen { on_write: OnWrite },
    /// Its events finish with no ending, as a lost guest agent's do.
    Vanishes,
}

/// What a held process does with a write.
#[derive(Debug, Clone, Copy)]
enum OnWrite {
    /// Takes it, printing it back when it echoes.
    Takes { echo: bool },
    /// Is gone by then, as a process that ended between the caller's look
    /// and its write: the write finds no process, and the ending, when there
    /// is one, follows it.
    Gone(Option<Ending>),
    /// Has closed its input, and runs on.
    ClosedItsInput,
    /// Refuses for a reason that is not the process's own.
    Refuses,
}

impl ScriptedProcess {
    /// Prints `output` and ends as `ending`.
    #[must_use]
    pub fn ends(output: &str, ending: Ending) -> Self {
        Self {
            output: said(output),
            stream: Stream::Stdout,
            then: Then::Ends {
                ending,
                abandoned: false,
            },
        }
    }

    /// Prints `output` and exits with `code`.
    #[must_use]
    pub fn exits(output: &str, code: i32) -> Self {
        Self::ends(output, Ending::Exited(code))
    }

    /// Prints `output` and ends as `ending` with its output still open, as a
    /// process whose descendant held the pipe past the drain's grace.
    #[must_use]
    pub fn ends_abandoned(output: &str, ending: Ending) -> Self {
        Self {
            output: said(output),
            stream: Stream::Stdout,
            then: Then::Ends {
                ending,
                abandoned: true,
            },
        }
    }

    /// Prints `output` and stays open until the suite ends it or a kill does.
    #[must_use]
    pub fn stays_open(output: &str) -> Self {
        Self::open(output, OnWrite::Takes { echo: false })
    }

    /// Stays open and prints back whatever is written to it.
    #[must_use]
    pub fn echoes() -> Self {
        Self::open("", OnWrite::Takes { echo: true })
    }

    /// Prints `output`, stays open, and ends as `ending` at the first write,
    /// which finds it gone.
    #[must_use]
    pub fn ends_when_written(output: &str, ending: Ending) -> Self {
        Self::open(output, OnWrite::Gone(Some(ending)))
    }

    /// Prints `output`, stays open, and is gone at the first write, with no
    /// ending following until the suite ends it.
    #[must_use]
    pub fn gone_when_written(output: &str) -> Self {
        Self::open(output, OnWrite::Gone(None))
    }

    /// Prints `output`, stays open, and has closed its input: a write is
    /// refused as such, and the process runs on.
    #[must_use]
    pub fn closes_its_input(output: &str) -> Self {
        Self::open(output, OnWrite::ClosedItsInput)
    }

    /// Prints `output`, stays open, and refuses writes for a reason that is
    /// not the process's own.
    #[must_use]
    pub fn refuses_writes(output: &str) -> Self {
        Self::open(output, OnWrite::Refuses)
    }

    /// Prints `output`, then its events finish with no ending, as a lost
    /// guest agent's do.
    #[must_use]
    pub fn vanishes(output: &str) -> Self {
        Self {
            output: said(output),
            stream: Stream::Stdout,
            then: Then::Vanishes,
        }
    }

    /// Prints its output on standard error instead.
    #[must_use]
    pub const fn on_stderr(mut self) -> Self {
        self.stream = Stream::Stderr;
        self
    }

    fn open(output: &str, on_write: OnWrite) -> Self {
        Self {
            output: said(output),
            stream: Stream::Stdout,
            then: Then::StaysOpen { on_write },
        }
    }
}

/// `output` as one chunk; nothing for no output.
fn said(output: &str) -> Option<Bytes> {
    (!output.is_empty()).then(|| Bytes::copy_from_slice(output.as_bytes()))
}

/// A process the guest agent holds: where its events go, and what it does with
/// a write.
#[derive(Debug)]
struct Held {
    id: ProcessId,
    feed: Feed,
    on_write: OnWrite,
}

/// A guest agent that runs scripted processes and records what it was asked.
#[derive(Debug, Default)]
pub struct ScriptedGuest {
    scripts: Mutex<VecDeque<ScriptedProcess>>,
    ids: AtomicU64,
    spawned: Mutex<Vec<Spawn>>,
    written: Mutex<Vec<(ProcessId, Bytes)>>,
    killed: Mutex<Vec<ProcessId>>,
    held: Mutex<Vec<Held>>,
    /// Processes it no longer holds whose events stay open, as when an
    /// guest agent lost a process before its ending reached the caller.
    forgotten: Mutex<Vec<Held>>,
}

impl ScriptedGuest {
    /// A guest agent whose spawns run `scripts`, in order.
    #[must_use]
    pub fn new(scripts: impl IntoIterator<Item = ScriptedProcess>) -> Self {
        Self {
            scripts: Mutex::new(scripts.into_iter().collect()),
            ..Self::default()
        }
    }

    /// Every spawn it was asked for, in order.
    #[must_use]
    pub fn spawned(&self) -> Vec<Spawn> {
        locked(&self.spawned).clone()
    }

    /// Every write it was asked for, in order.
    #[must_use]
    pub fn written(&self) -> Vec<(ProcessId, Bytes)> {
        locked(&self.written).clone()
    }

    /// Every kill it was asked for, in order.
    #[must_use]
    pub fn killed(&self) -> Vec<ProcessId> {
        locked(&self.killed).clone()
    }

    /// Ends the held process `id` as `ending`; whether it held one.
    pub fn end(&self, id: ProcessId, ending: Ending) -> bool {
        let Some(held) = self.release(id) else {
            return false;
        };
        held.feed.end(ending, false);
        true
    }

    /// Stops holding process `id` while its events stay open; whether it
    /// held one.
    pub fn forget(&self, id: ProcessId) -> bool {
        self.release(id)
            .map(|held| locked(&self.forgotten).push(held))
            .is_some()
    }

    fn release(&self, id: ProcessId) -> Option<Held> {
        let mut held = locked(&self.held);
        let at = held.iter().position(|open| open.id == id)?;
        Some(held.swap_remove(at))
    }
}

/// `mutex`'s guard. A suite that panicked holding it has already failed, and
/// what it recorded is still worth reading.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The guest agent's refusal, saying `detail`.
fn refused(detail: &str) -> af_guest_wire::Error {
    std::io::Error::other(detail).into()
}

#[async_trait::async_trait]
impl GuestAgent for ScriptedGuest {
    async fn spawn(&self, spawn: &Spawn) -> af_guest_wire::Result<Process> {
        locked(&self.spawned).push(spawn.clone());
        let script = locked(&self.scripts)
            .pop_front()
            .ok_or_else(|| refused(NO_SCRIPT))?;
        let id = ProcessId::new(self.ids.fetch_add(1, Ordering::SeqCst) + 1);
        let (feed, events) = Events::channel();
        if let Some(data) = script.output {
            feed.output(script.stream, data);
        }
        match script.then {
            Then::Ends { ending, abandoned } => feed.end(ending, abandoned),
            Then::StaysOpen { on_write } => {
                locked(&self.held).push(Held { id, feed, on_write });
            }
            Then::Vanishes => drop(feed),
        }
        Ok(Process { id, events })
    }

    async fn write(&self, process: ProcessId, data: Bytes) -> af_guest_wire::Result<()> {
        locked(&self.written).push((process, data.clone()));
        let held = locked(&self.held);
        let open = held
            .iter()
            .find(|open| open.id == process)
            .ok_or_else(af_guest_wire::error::unknown_process_refused)?;
        let on_write = open.on_write;
        match on_write {
            OnWrite::Takes { echo } => {
                if echo {
                    open.feed.output(Stream::Stdout, data);
                }
                Ok(())
            }
            OnWrite::ClosedItsInput => Err(af_guest_wire::error::input_closed_refused()),
            OnWrite::Refuses => Err(refused(WRITE_REFUSED)),
            OnWrite::Gone(ending) => {
                // `end` takes the lock this holds.
                drop(held);
                if let Some(ending) = ending {
                    self.end(process, ending);
                }
                Err(af_guest_wire::error::unknown_process_refused())
            }
        }
    }

    async fn kill(&self, process: ProcessId) -> af_guest_wire::Result<()> {
        locked(&self.killed).push(process);
        self.end(process, Ending::Signaled(KILLED))
            .then_some(())
            .ok_or_else(af_guest_wire::error::unknown_process_refused)
    }
}

#[cfg(test)]
mod tests {
    use af_guest_wire::Ending;
    use afr_guest_client::{GuestAgent as _, Spawn};
    use bytes::Bytes;

    use super::{ScriptedGuest, ScriptedProcess};

    #[tokio::test]
    async fn scripted_guest_exercises_each_write_behaviour_and_records_writes()
    -> af_guest_wire::Result<()> {
        let guest = ScriptedGuest::new([
            ScriptedProcess::echoes(),
            ScriptedProcess::ends_when_written("bye", Ending::Exited(0)),
            ScriptedProcess::gone_when_written("gone"),
            ScriptedProcess::closes_its_input("closed"),
            ScriptedProcess::refuses_writes("refused"),
        ]);
        let req = Spawn::program("sh");

        let echo = guest.spawn(&req).await?;
        guest.write(echo.id, Bytes::from_static(b"hi")).await?;
        for _ in 0..4 {
            let proc = guest.spawn(&req).await?;
            assert!(
                guest
                    .write(proc.id, Bytes::from_static(b"x"))
                    .await
                    .err()
                    .is_some()
            );
        }
        assert_eq!(guest.written().len(), 5);
        Ok(())
    }
}
