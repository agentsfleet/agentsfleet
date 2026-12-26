//! The scheduler of a standalone harness: timers and recurring crons kept in
//! one file under a directory the embedder names, so they survive a restart.
//! One scheduler holds a directory at a time: it reads the file once and
//! rewrites it whole, so a second would overwrite the first's timers.
//!
//! It keeps no clock. The embedder calls [`LocalScheduler::due`] when it
//! likes, and gets each timer whose moment has come, once: a recurring cron
//! moves on to its next moment after `now` (skipping missed downtime ticks)
//! until `max_iterations` is reached; a one-shot timer retires after firing.
//! Every change is written through before the call answers.
//!
//! It keeps no task either, so a cron's `persistent` is kept and listed, and
//! every cron lasts until it is cancelled or spent. A program that serves
//! several conversations opens one directory for each, since a message in one
//! wakes the timers of them all.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use serde_json::{Value, json};

use super::moment::next_after;
use super::store::{Book, Kept, Store};
use super::{ScheduleFuture, Scheduler, TimerCondition, TimerRequest};
use crate::tools::{Refusal, code};
use crate::transcript::CallRef;

/// The zone an expression is read in when a timer names none.
const UTC: &str = "UTC";
/// What an id no timer has reads back, before the id.
const UNKNOWN: &str = "no timer has the id";
/// What a request naming neither mode reads back.
const BAD_MODE: &str = "specify exactly one of duration_seconds or cron_expression";

/// A timer whose moment came, as [`LocalScheduler::due`] hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    /// The timer's id, as `schedule(action: "list")` names it.
    pub id: String,
    /// Prompt the run is asked to process.
    pub message: String,
    /// The moment it was due.
    pub at: SystemTime,
}

/// Timers kept in a file, fired when the embedder asks what is due.
#[derive(Debug)]
pub struct LocalScheduler {
    store: Arc<Store>,
}

impl LocalScheduler {
    /// The scheduler whose timers are kept under `directory`, holding whatever
    /// an earlier one kept there. It holds the directory until it is dropped
    /// and any save it had begun is written: a `schedule` call dropped midway
    /// finishes its save, so opening the directory again right after can still
    /// find it held.
    ///
    /// # Errors
    /// The directory cannot be made or locked, another scheduler holds it
    /// ([`io::ErrorKind::WouldBlock`]), or the file is there and cannot be
    /// read, or does not hold timers.
    pub fn open(directory: impl AsRef<Path>) -> io::Result<Self> {
        let store = Arc::new(Store::open(directory.as_ref())?);
        Ok(Self { store })
    }

    /// Every timer whose moment is at or before `now`, once: each recurring
    /// cron moves to its next moment after `now` (retiring once
    /// `max_iterations` is reached), and each one-shot timer is retired. It
    /// writes the file on the calling thread when a timer is due.
    ///
    /// # Errors
    /// `now` is outside the range a moment is kept in, or the file could not
    /// be written; then nothing is handed over and nothing moves.
    pub fn due(&self, now: SystemTime) -> io::Result<Vec<Due>> {
        let now = Timestamp::try_from(now).map_err(io::Error::other)?;
        let mut book = self.store.held();
        let mut kept = book.timers.clone();
        let mut due = Vec::new();
        let mut retired = Vec::new();
        for (idx, timer) in kept.iter_mut().enumerate() {
            if timer.fire_at > now {
                continue;
            }
            let at = timer.fire_at;
            due.push(Due {
                id: timer.id.clone(),
                message: timer.prompt.clone(),
                at: SystemTime::try_from(at).map_err(io::Error::other)?,
            });
            timer.fired_count = timer.fired_count.saturating_add(1);
            let exhausted = timer
                .max_iterations
                .is_some_and(|max| timer.fired_count >= max);
            match timer.cron_expression.as_deref() {
                Some(cron) if !exhausted => {
                    let tz = timer.timezone.as_deref().unwrap_or(UTC);
                    timer.fire_at = next_after(cron, tz, now, Some(at)).map_err(refused_io)?;
                }
                _ => retired.push(idx),
            }
        }
        if due.is_empty() {
            return Ok(due);
        }
        for idx in retired.into_iter().rev() {
            kept.remove(idx);
        }
        let changed = Book {
            next_id: book.next_id,
            timers: kept,
        };
        self.store.write(&changed)?;
        *book = changed;
        Ok(due)
    }

    /// Retires every one-shot timer that was to wake early on a message, now
    /// that one arrived from `sender`. Call it when a message reaches the
    /// conversation, or the timer still fires after the reply it waited for.
    /// It writes the file on the calling thread when a timer is retired.
    ///
    /// # Errors
    /// The file could not be written; then nothing is retired.
    pub fn message_arrived(&self, sender: Option<&str>) -> io::Result<()> {
        let mut book = self.store.held();
        let waits = |timer: &&Kept| match timer.cancel_condition {
            TimerCondition::Never => true,
            TimerCondition::Any => false,
            TimerCondition::Sender => timer.cancel_sender_id.as_deref() != sender,
        };
        let timers: Vec<Kept> = book.timers.iter().filter(waits).cloned().collect();
        if timers.len() < book.timers.len() {
            let changed = Book {
                next_id: book.next_id,
                timers,
            };
            self.store.write(&changed)?;
            *book = changed;
        }
        Ok(())
    }
}

impl Scheduler for LocalScheduler {
    fn create<'a>(&'a self, call: &'a CallRef, request: TimerRequest<'a>) -> ScheduleFuture<'a> {
        let (call, drafted) = (call.clone(), draft(call, &request));
        let run_id = request.run_id.to_owned();
        Box::pin(Arc::clone(&self.store).changed(move |book| {
            let asked = |kept: &&Kept| kept.run_id == run_id && kept.added_by == call;
            if let Some(added) = book.timers.iter().find(asked) {
                return Ok(added.view().to_string());
            }
            let named = drafted?;
            book.next_id += 1;
            let kept = named(format!("timer-{}", book.next_id));
            let answer = kept.view().to_string();
            book.timers.push(kept);
            Ok(answer)
        }))
    }

    fn list<'a>(&'a self, _starting_after: Option<&'a str>) -> ScheduleFuture<'a> {
        let views: Vec<Value> = self.store.held().timers.iter().map(Kept::view).collect();
        let listed = json!({ "timers": views }).to_string();
        Box::pin(std::future::ready(Ok(listed)))
    }

    fn cancel<'a>(&'a self, _call: &'a CallRef, timer_id: &'a str) -> ScheduleFuture<'a> {
        let timer_id = timer_id.to_owned();
        Box::pin(Arc::clone(&self.store).changed(move |book| {
            if !book.timers.iter().any(|timer| timer.id == timer_id) {
                return Err(unknown(&timer_id));
            }
            book.timers.retain(|timer| timer.id != timer_id);
            Ok(String::new())
        }))
    }
}

/// The timer `request` asks for, once it is given its id.
fn draft(
    call: &CallRef,
    request: &TimerRequest<'_>,
) -> Result<impl FnOnce(String) -> Kept + use<>, Refusal> {
    let now = Timestamp::now();
    let (timer_type, fire_at, cron_expression, timezone) =
        match (request.duration_seconds, request.cron_expression) {
            (Some(seconds), None) => {
                let at = now
                    .saturating_add(Duration::from_secs(seconds))
                    .unwrap_or(Timestamp::MAX);
                ("one_shot".to_owned(), at, None, None)
            }
            (None, Some(cron)) => {
                let tz = request.timezone.unwrap_or(UTC).to_owned();
                let at = next_after(cron, &tz, now, None)?;
                ("cron".to_owned(), at, Some(cron.to_owned()), Some(tz))
            }
            _ => return Err(Refusal::new(code::INVALID_ARGUMENTS, BAD_MODE)),
        };
    let (prompt, added_by) = (request.prompt.to_owned(), call.clone());
    let run_id = request.run_id.to_owned();
    let cancel_condition = request.timer_condition.unwrap_or(TimerCondition::Never);
    let cancel_sender_id = request.cancel_sender_id.map(str::to_owned);
    let (exact_timing, persistent) = (request.exact_timing, request.persistent);
    let max_iterations = request.max_iterations;
    Ok(move |id| Kept {
        id,
        timer_type,
        prompt,
        fire_at,
        cancel_condition,
        cancel_sender_id,
        cron_expression,
        timezone,
        exact_timing,
        max_iterations,
        fired_count: 0,
        persistent,
        run_id,
        added_by,
    })
}

/// What a call naming no timer's id reads back.
fn unknown(id: &str) -> Refusal {
    Refusal::new(code::SCHEDULE_NOT_FOUND, format!("{UNKNOWN} {id}"))
}

/// A refusal where the embedder reads an I/O failure.
fn refused_io(refusal: Refusal) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, refusal.detail)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// Saving waits on the disk, or on another save. It waits on a thread of
    /// its own, so a model still streams and a timer still fires meanwhile.
    #[tokio::test]
    async fn a_timer_being_saved_leaves_the_runtimes_thread_free() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let scheduler = LocalScheduler::open(directory.path())?;
        let store = Arc::clone(&scheduler.store);
        let (holding, held) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let saving = std::thread::spawn(move || {
            let _book = store.held();
            let _waiting = holding.send(());
            // Long enough to see the case blocked, never long enough to hang it.
            let _released = released.recv_timeout(Duration::from_secs(2));
        });
        held.recv().map_err(io::Error::other)?;

        let call = CallRef {
            step: 1,
            index: 0,
            call_id: "call-1".to_owned(),
        };
        let request = TimerRequest {
            run_id: "run-1",
            prompt: "check deploy",
            duration_seconds: Some(60),
            timer_condition: None,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: false,
            max_iterations: None,
            persistent: false,
        };
        let mut creating = scheduler.create(&call, request);
        let blocked = futures_util::FutureExt::now_or_never(creating.as_mut());

        assert!(blocked.is_none(), "{blocked:?}");
        drop(release);
        assert!(saving.join().is_ok(), "the other save ends");
        assert!(creating.await.is_ok(), "the timer is saved in its turn");
        Ok(())
    }
}
