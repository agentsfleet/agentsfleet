//! Where the local scheduler keeps its timers: one file, under a directory one
//! scheduler holds at a time.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::TimerCondition;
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
/// A save whose directory would not flush: a crash soon after can lose it.
const EVENT_UNFLUSHED: &str = "schedule_directory_unflushed";
/// A lock not given up: the directory can read as held until its descriptors
/// close.
const EVENT_LOCK_KEPT: &str = "schedule_lock_kept";

/// One kept timer, as the file holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Kept {
    pub(super) id: String,
    pub(super) timer_type: String,
    pub(super) prompt: String,
    pub(super) fire_at: Timestamp,
    pub(super) cancel_condition: TimerCondition,
    pub(super) cancel_sender_id: Option<String>,
    pub(super) cron_expression: Option<String>,
    pub(super) timezone: Option<String>,
    pub(super) exact_timing: bool,
    pub(super) max_iterations: Option<u32>,
    pub(super) fired_count: u32,
    pub(super) persistent: bool,
    /// The run whose call created it, and that call, so a retry of it adds
    /// nothing.
    pub(super) run_id: String,
    pub(super) added_by: CallRef,
}

impl Kept {
    /// What the model reads of it.
    pub(super) fn view(&self) -> Value {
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
pub(super) struct Book {
    /// The number the next timer's id takes.
    pub(super) next_id: u64,
    pub(super) timers: Vec<Kept>,
}

/// The timers in memory, the directory their file is in, and its lock.
#[derive(Debug)]
pub(super) struct Store {
    directory: PathBuf,
    book: Mutex<Book>,
    lock: fs::File,
}

impl Store {
    /// The timers kept under `directory`, whose lock this takes.
    pub(super) fn open(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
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
            directory: directory.to_owned(),
            book: Mutex::new(book),
            lock,
        })
    }

    /// The timers. Every change is one whole replacement, so a panicking
    /// holder leaves them whole.
    pub(super) fn held(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes `book` to the file, through a scratch file it then replaces.
    ///
    /// The scratch file is flushed to disk before it takes the file's name: a
    /// rename alone can outlive a crash that the bytes it names did not.
    pub(super) fn write(&self, book: &Book) -> io::Result<()> {
        let written = serde_json::to_vec_pretty(book).map_err(io::Error::other)?;
        let scratch = self.directory.join(SCRATCH);
        let mut file = fs::File::create(&scratch)?;
        file.write_all(&written)?;
        file.sync_all()?;
        fs::rename(scratch, self.directory.join(FILE))?;
        // The file holds the change now, so a directory that will not flush
        // is not a change unsaved: answering so would leave memory behind the
        // disk. Only Unix opens a directory to flush it.
        #[cfg(unix)]
        if let Err(error) = fs::File::open(&self.directory).and_then(|held| held.sync_all()) {
            tracing::warn!(event = EVENT_UNFLUSHED, %error);
        }
        Ok(())
    }

    /// Applies `change` to a copy of the book, writes it, and keeps it; the
    /// answer is what `change` answered. It waits for the disk, so it runs off
    /// the runtime's thread, and once started it finishes even when the call
    /// that asked for it is dropped.
    pub(super) async fn changed(
        self: Arc<Self>,
        change: impl FnOnce(&mut Book) -> Result<String, Refusal> + Send + 'static,
    ) -> Result<String, Refusal> {
        let saving = tokio::task::spawn_blocking(move || {
            let mut book = self.held();
            let mut copy = Book {
                next_id: book.next_id,
                timers: book.timers.clone(),
            };
            let answer = change(&mut copy)?;
            self.write(&copy).map_err(|failure| unsaved(&failure))?;
            *book = copy;
            drop(book);
            Ok(answer)
        });
        saving
            .await
            .unwrap_or_else(|failure| Err(unsaved(&failure)))
    }
}

impl Drop for Store {
    /// Closing the file frees its lock only once every copy of the descriptor
    /// is closed, and a process starting as this drops may hold one.
    fn drop(&mut self) {
        if let Err(error) = self.lock.unlock() {
            tracing::warn!(event = EVENT_LOCK_KEPT, %error);
        }
    }
}

/// What a change that did not reach the file reads back.
fn unsaved(failure: &dyn std::error::Error) -> Refusal {
    Refusal::new(code::SCHEDULE_UNSAVED, failure.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::tools::logged::Logged;

    /// A directory that takes a file and will not be opened cannot be flushed.
    /// The save stands, and the operator is told it may not outlive a crash.
    #[cfg(unix)]
    #[test]
    fn a_save_whose_directory_will_not_flush_stands_and_is_warned_of() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let allow = |mode| fs::set_permissions(directory.path(), fs::Permissions::from_mode(mode));
        let logged = Arc::new(Logged::default());
        let book = Book {
            next_id: 7,
            timers: Vec::new(),
        };

        allow(0o300)?;
        let saved = tracing::subscriber::with_default(Arc::clone(&logged), || store.write(&book));
        let flushes = fs::File::open(directory.path()).is_ok();
        allow(0o700)?;

        assert!(saved.is_ok(), "{saved:?}");
        let kept: Book = serde_json::from_slice(&fs::read(directory.path().join(FILE))?)?;
        assert_eq!(kept.next_id, 7, "the file holds the save");
        let mut events = Vec::new();
        for (level, mut fields) in logged.take() {
            events.push((level, fields.remove("event").unwrap_or_default()));
        }
        // Root opens any directory, so nothing is left to warn of.
        let warned = (
            tracing::Level::WARN,
            "schedule_directory_unflushed".to_owned(),
        );
        assert_eq!(events, if flushes { vec![] } else { vec![warned] });
        Ok(())
    }

    /// A process starting as the store drops can inherit the lock file. The
    /// lock is given up all the same, so the directory opens again at once.
    #[test]
    fn a_dropped_stores_directory_opens_while_its_lock_file_is_still_open_elsewhere()
    -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let inherited = store.lock.try_clone()?;

        drop(store);
        let reopened = Store::open(directory.path());

        assert!(reopened.is_ok(), "{reopened:?}");
        drop(inherited);
        Ok(())
    }
}
