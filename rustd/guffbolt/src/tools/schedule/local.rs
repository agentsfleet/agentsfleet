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

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::moment::next_after;
use super::{ScheduleFuture, Scheduler, TimerCondition, TimerRequest};
use crate::tools::{Refusal, code};
use crate::transcript::CallRef;

/// The file timers are kept in, under the embedder's directory.
const FILE: &str = "schedules.json";
/// Where a write lands before it replaces the file, so a crash mid-write
/// leaves the last whole one.
const SCRATCH: &str = "schedules.json.partial";
/// The file a scheduler keeps locked for as long as it lives.
const LOCK: &str = "schedules.lock";
/// What opening a directory another scheduler holds reads back.
const HELD: &str = "another scheduler holds this directory's timers";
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

/// One kept timer, as the file holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    id: String,
    timer_type: String,
    prompt: String,
    fire_at: Timestamp,
    cancel_condition: TimerCondition,
    cancel_sender_id: Option<String>,
    cron_expression: Option<String>,
    timezone: Option<String>,
    exact_timing: bool,
    max_iterations: Option<u32>,
    fired_count: u32,
    persistent: bool,
    /// The call that created it, so a retry of that call adds nothing.
    added_by: CallRef,
}

impl Kept {
    /// What the model reads of it.
    fn view(&self) -> Value {
        json!({
            "timer_id": self.id,
            "timer_type": self.timer_type,
            "prompt": self.prompt,
            "fire_at": self.fire_at.to_string(),
            "cancel_condition": self.cancel_condition.as_str(),
            "cancel_sender_id": self.cancel_sender_id,
            "cron_expression": self.cron_expression,
            "timezone": self.timezone,
            "exact_timing": self.exact_timing,
            "max_iterations": self.max_iterations,
            "fired_count": self.fired_count,
            "persistent": self.persistent,
        })
    }
}

/// Everything the file holds.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    /// The number the next timer's id takes.
    next_id: u64,
    timers: Vec<Kept>,
}

/// Timers kept in a file, fired when the embedder asks what is due.
#[derive(Debug)]
pub struct LocalScheduler {
    directory: PathBuf,
    book: Mutex<Book>,
    /// Locked until the scheduler is dropped: closing the file frees it.
    _lock: fs::File,
}

impl LocalScheduler {
    /// The scheduler whose timers are kept under `directory`, holding whatever
    /// an earlier one kept there. It holds the directory until it is dropped.
    ///
    /// # Errors
    /// The directory cannot be made or locked, another scheduler holds it
    /// ([`io::ErrorKind::WouldBlock`]), or the file is there and cannot be
    /// read, or does not hold timers.
    pub fn open(directory: impl AsRef<Path>) -> io::Result<Self> {
        let directory = directory.as_ref().to_owned();
        fs::create_dir_all(&directory)?;
        let lock = fs::File::create(directory.join(LOCK))?;
        let locked = lock.try_lock();
        if matches!(locked, Err(fs::TryLockError::WouldBlock)) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, HELD));
        }
        locked?;
        let book = match fs::read(directory.join(FILE)) {
            Ok(held) => serde_json::from_slice(&held).map_err(io::Error::other)?,
            Err(missing) if missing.kind() == io::ErrorKind::NotFound => Book::default(),
            Err(unreadable) => return Err(unreadable),
        };
        Ok(Self {
            directory,
            book: Mutex::new(book),
            _lock: lock,
        })
    }

    /// Every timer whose moment is at or before `now`, once: each recurring
    /// cron moves to its next moment after `now` (retiring once
    /// `max_iterations` is reached), and each one-shot timer is retired.
    ///
    /// # Errors
    /// `now` is outside the range a moment is kept in, or the file could not
    /// be written; then nothing is handed over and nothing moves.
    pub fn due(&self, now: SystemTime) -> io::Result<Vec<Due>> {
        let now = Timestamp::try_from(now).map_err(io::Error::other)?;
        let mut book = self.held();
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
                    timer.fire_at = next_after(cron, tz, now).map_err(refused_io)?;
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
        self.write(&changed)?;
        *book = changed;
        Ok(due)
    }

    /// The timers. Every change is one whole replacement, so a panicking
    /// holder leaves them whole.
    fn held(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes `book` to the file, through a scratch file it then replaces.
    ///
    /// The scratch file is flushed to disk before it takes the file's name,
    /// and the directory after: a rename alone can outlive a crash that the
    /// bytes it names did not.
    fn write(&self, book: &Book) -> io::Result<()> {
        let written = serde_json::to_vec_pretty(book).map_err(io::Error::other)?;
        let scratch = self.directory.join(SCRATCH);
        let mut file = fs::File::create(&scratch)?;
        file.write_all(&written)?;
        file.sync_all()?;
        fs::rename(scratch, self.directory.join(FILE))?;
        // Only Unix opens a directory to flush it; elsewhere the rename is
        // the last step there is.
        #[cfg(unix)]
        fs::File::open(&self.directory)?.sync_all()?;
        Ok(())
    }

    /// Applies `change` to a copy of the book, writes it, and keeps it; the
    /// answer is what `change` answered.
    fn changed(
        &self,
        change: impl FnOnce(&mut Book) -> Result<String, Refusal>,
    ) -> Result<String, Refusal> {
        let mut book = self.held();
        let mut copy = Book {
            next_id: book.next_id,
            timers: book.timers.clone(),
        };
        let answer = change(&mut copy)?;
        self.write(&copy)
            .map_err(|unsaved| Refusal::new(code::SCHEDULE_UNSAVED, unsaved.to_string()))?;
        *book = copy;
        Ok(answer)
    }

    /// What `read` answers of the book as it stands.
    fn read(&self, read: impl FnOnce(&Book) -> Result<String, Refusal>) -> Result<String, Refusal> {
        read(&self.held())
    }
}

impl Scheduler for LocalScheduler {
    fn create<'a>(&'a self, call: &'a CallRef, request: TimerRequest<'a>) -> ScheduleFuture<'a> {
        Box::pin(std::future::ready(self.changed(|book| {
            if let Some(added) = book.timers.iter().find(|kept| kept.added_by == *call) {
                return Ok(added.view().to_string());
            }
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
                        let at = next_after(cron, &tz, now)?;
                        ("cron".to_owned(), at, Some(cron.to_owned()), Some(tz))
                    }
                    _ => return Err(Refusal::new(code::INVALID_ARGUMENTS, BAD_MODE)),
                };
            book.next_id += 1;
            let kept = Kept {
                id: format!("timer-{}", book.next_id),
                timer_type,
                prompt: request.prompt.to_owned(),
                fire_at,
                cancel_condition: request.timer_condition.unwrap_or(TimerCondition::Never),
                cancel_sender_id: request.cancel_sender_id.map(str::to_owned),
                cron_expression,
                timezone,
                exact_timing: request.exact_timing,
                max_iterations: request.max_iterations,
                fired_count: 0,
                persistent: request.persistent,
                added_by: call.clone(),
            };
            let answer = kept.view().to_string();
            book.timers.push(kept);
            Ok(answer)
        })))
    }

    fn list(&self) -> ScheduleFuture<'_> {
        Box::pin(std::future::ready(self.read(|book| {
            let views: Vec<Value> = book.timers.iter().map(Kept::view).collect();
            Ok(json!({ "timers": views }).to_string())
        })))
    }

    fn cancel<'a>(&'a self, _call: &'a CallRef, timer_id: &'a str) -> ScheduleFuture<'a> {
        Box::pin(std::future::ready(self.changed(|book| {
            if !book.timers.iter().any(|timer| timer.id == timer_id) {
                return Err(unknown(timer_id));
            }
            book.timers.retain(|timer| timer.id != timer_id);
            Ok(String::new())
        })))
    }
}

/// What a call naming no timer's id reads back.
fn unknown(id: &str) -> Refusal {
    Refusal::new(code::SCHEDULE_NOT_FOUND, format!("{UNKNOWN} {id}"))
}

/// A refusal where the embedder reads an I/O failure.
fn refused_io(refusal: Refusal) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, refusal.detail)
}
