//! The environment of a standalone harness: this host's processes and the
//! files under one directory.
//!
//! A process runs as the user that runs the harness, with that user's reach,
//! so `LocalEnv` confines nothing a command chooses to do: it is for a
//! harness on a developer's machine. An embedder whose host holds what a
//! command must not read, such as a provider key, gives its tools a sandbox
//! instead and never this.
//!
//! A process starts with only the variables its spawn names and a search
//! path, never the harness's own environment, and leads a process group of
//! its own, which a stop or a timeout kills whole ([`process`]). It runs on
//! pipes, or on a pseudo-terminal when its spawn asks for one on a Unix host
//! ([`terminal`]). A path is held under the root by name and, once resolved,
//! by where its deepest existing part really is, so a link out of the root
//! is refused.

mod files;
mod process;
mod search;
#[cfg(unix)]
mod terminal;

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;

use self::process::Watch;
use super::error::Result;
use super::{
    Env, EnvError, EnvErrorKind, EnvFuture, FileContent, Found, Listing, Process, ProcessId,
    Search, Spawn, pipe,
};

/// What a path that leaves the root reads back.
const LEAVES_ROOT: &str = "the path leaves the working directory";
/// What a call naming a process the environment no longer holds reads back.
const UNKNOWN_PROCESS: &str = "no such process";
/// What a write to a process that closed its input reads back.
const INPUT_CLOSED: &str = "the process closed its input";
/// What a spawn with no program reads back.
const NO_PROGRAM: &str = "a spawn names no program";

/// One running process, as the environment reaches it.
#[derive(Debug)]
struct Running {
    input: mpsc::UnboundedSender<Bytes>,
    kill: Arc<Notify>,
}

/// This host's processes and the files under one directory.
///
/// It confines the file calls and nothing a command does:
///
/// - **Files are held under the root.** A path is refused by name when it
///   holds `..` or is absolute outside the root, and by link when the deepest
///   part of it that exists resolves outside the root.
/// - **A process starts with a cleared environment.** It gets a fixed search
///   path, `/usr/local/bin:/usr/bin:/bin`, and the variables given to
///   [`LocalEnv::with_variable`] or named by its [`Spawn`], which may replace
///   that path. Nothing else of the harness's own environment reaches it.
/// - **A command is otherwise unconfined.** It runs as the user that runs the
///   harness, so it can read, write and connect to whatever that user can,
///   outside the root included. Use `LocalEnv` on a machine you would let the
///   model use as that user, or implement [`Env`] over a sandbox.
/// - **A process is tracked until it exits and its output closes**, or until
///   two seconds after it exits when something it started still holds the
///   output open. Until then a kill or its timeout kills it and, on a Unix
///   host, every process then in its group. What it leaves running after
///   that, such as a job it put in the background, is not tracked, and
///   nothing here ends it.
///
/// Dropping a `LocalEnv` ends every process it still tracks, as a kill does.
pub struct LocalEnv {
    root: PathBuf,
    /// What every process gets beside its search path.
    variables: BTreeMap<String, String>,
    shown: String,
    running: Arc<Mutex<BTreeMap<ProcessId, Running>>>,
    next: AtomicU64,
}

impl LocalEnv {
    /// An environment rooted at `root`, which must exist; the model knows the
    /// root by its absolute path.
    ///
    /// # Errors
    /// `root` does not exist or cannot be resolved.
    pub fn new(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = std::fs::canonicalize(root)?;
        let shown = root.display().to_string();
        Ok(Self {
            root,
            variables: BTreeMap::new(),
            shown,
            running: Arc::default(),
            next: AtomicU64::new(1),
        })
    }

    /// The same environment, every process it starts given the variable `name`
    /// as `value`: a `PATH` that finds the user's own tools, or the `HOME` their
    /// settings are under. The model can print it, so give it no secret the
    /// model must not read.
    #[must_use]
    pub fn with_variable(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.variables.insert(name.into(), value.into());
        self
    }

    /// The processes still running.
    fn running(&self) -> MutexGuard<'_, BTreeMap<ProcessId, Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `path` under the root, or the refusal: no `..`, no absolute path
    /// outside the root, and no link out of it along the way.
    async fn resolve(&self, path: &str) -> Result<PathBuf> {
        let given = Path::new(path);
        let relative = given.strip_prefix(&self.root).unwrap_or(given);
        let climbs = relative.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        });
        if climbs {
            return Err(EnvError::new(EnvErrorKind::PathRefused, LEAVES_ROOT));
        }
        let full = self.root.join(relative);
        let mut probe = Some(full.as_path());
        while let Some(part) = probe {
            if let Ok(real) = tokio::fs::canonicalize(part).await {
                if !real.starts_with(&self.root) {
                    return Err(EnvError::new(EnvErrorKind::PathRefused, LEAVES_ROOT));
                }
                break;
            }
            if tokio::fs::symlink_metadata(part)
                .await
                .is_ok_and(|meta| meta.file_type().is_symlink())
            {
                return Err(EnvError::new(EnvErrorKind::PathRefused, LEAVES_ROOT));
            }
            probe = part.parent();
        }
        Ok(full)
    }

    /// Makes the directories `full`, a path `resolve` answered, is written
    /// under. A path with no parent is the root itself, which is there.
    async fn make_parent(&self, full: &Path) -> Result<()> {
        tokio::fs::create_dir_all(full.parent().unwrap_or(&self.root))
            .await
            .map_err(failed)
    }

    async fn start(&self, spawn: &Spawn) -> Result<Process> {
        let (program, args) = spawn
            .argv()
            .split_first()
            .filter(|(program, _)| !program.is_empty())
            .ok_or_else(|| EnvError::new(EnvErrorKind::Unavailable, NO_PROGRAM))?;
        let cwd = match spawn.working_directory() {
            Some(cwd) => self.resolve(cwd).await?,
            None => self.root.clone(),
        };
        let command = process::command(program, args, &cwd, &self.variables, spawn);
        let (input, queued) = mpsc::unbounded_channel();
        let (output, said) = mpsc::unbounded_channel();
        #[cfg(unix)]
        let started = if spawn.on_terminal() {
            terminal::on_terminal(command, output, queued)
        } else {
            process::on_pipes(command, output, queued)
        };
        // A host with no pseudo-terminal runs a terminal asked for on pipes.
        #[cfg(not(unix))]
        let started = process::on_pipes(command, output, queued);
        let child = started.map_err(failed)?;
        let id = ProcessId::new(self.next.fetch_add(1, Ordering::Relaxed));
        let kill = Arc::new(Notify::new());
        let (feed, events) = pipe();
        self.running().insert(
            id,
            Running {
                input,
                kill: Arc::clone(&kill),
            },
        );
        let watch = Watch {
            child,
            said,
            feed,
            kill,
            deadline: spawn
                .time_limit()
                .and_then(|limit| Instant::now().checked_add(limit)),
        };
        let running = Arc::clone(&self.running);
        tokio::spawn(async move {
            watch.run().await;
            running
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
        });
        Ok(Process {
            id,
            events: Box::new(events),
        })
    }
}

/// Shows no variable: one may hold a credential.
impl fmt::Debug for LocalEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalEnv")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl Drop for LocalEnv {
    /// A watcher outlives the environment that started its process, so each
    /// is told to kill, as [`Env::kill`] tells it: none is left running with
    /// no environment to name it to.
    fn drop(&mut self) {
        for running in self.running().values() {
            running.kill.notify_one();
        }
    }
}

impl Env for LocalEnv {
    fn root(&self) -> &str {
        &self.shown
    }

    fn spawn<'a>(&'a self, spawn: &'a Spawn) -> EnvFuture<'a, Process> {
        Box::pin(self.start(spawn))
    }

    fn write(&self, process: ProcessId, data: Bytes) -> EnvFuture<'_, ()> {
        let sent = self.running().get(&process).map_or_else(
            || Err(EnvError::new(EnvErrorKind::UnknownProcess, UNKNOWN_PROCESS)),
            |running| {
                running
                    .input
                    .send(data)
                    .map_err(|_closed| EnvError::new(EnvErrorKind::InputRefused, INPUT_CLOSED))
            },
        );
        Box::pin(std::future::ready(sent))
    }

    fn kill(&self, process: ProcessId) -> EnvFuture<'_, ()> {
        let killed = self.running().get(&process).map_or_else(
            || Err(EnvError::new(EnvErrorKind::UnknownProcess, UNKNOWN_PROCESS)),
            |running| {
                running.kill.notify_one();
                Ok(())
            },
        );
        Box::pin(std::future::ready(killed))
    }

    fn read_file<'a>(&'a self, path: &'a str, max_bytes: u64) -> EnvFuture<'a, FileContent> {
        Box::pin(async move {
            let full = self.resolve(path).await?;
            files::regular(&full, path).await?;
            let file = tokio::fs::File::open(&full).await.map_err(failed)?;
            let length = file.metadata().await.map(|metadata| metadata.len());
            files::read(file, length, max_bytes).await
        })
    }

    fn write_file<'a>(&'a self, path: &'a str, data: Bytes) -> EnvFuture<'a, ()> {
        Box::pin(async move {
            let full = self.resolve(path).await?;
            files::regular(&full, path).await?;
            self.make_parent(&full).await?;
            tokio::fs::write(&full, &data).await.map_err(failed)
        })
    }

    fn delete_file<'a>(&'a self, path: &'a str) -> EnvFuture<'a, ()> {
        Box::pin(async move {
            let full = self.resolve(path).await?;
            let metadata = tokio::fs::symlink_metadata(&full).await.map_err(failed)?;
            if !metadata.is_file() {
                return Err(EnvError::new(
                    EnvErrorKind::Unavailable,
                    format!("{path} is not a regular file"),
                ));
            }
            tokio::fs::remove_file(&full).await.map_err(failed)
        })
    }

    fn list_dir<'a>(&'a self, path: &'a str) -> EnvFuture<'a, Listing> {
        Box::pin(async move {
            let full = self.resolve(path).await?;
            let read = tokio::fs::read_dir(&full).await.map_err(failed)?;
            files::list(futures_util::stream::try_unfold(read, async |mut read| {
                read.next_entry()
                    .await
                    .map(|entry| entry.map(|entry| (entry, read)))
            }))
            .await
        })
    }

    fn search<'a>(&'a self, search: &'a Search) -> EnvFuture<'a, Found> {
        Box::pin(self.search_files(search))
    }
}

/// An operating-system failure, sorted: a name that is not there, or
/// anything else in the system's own words, keeping the typed cause.
fn failed(failure: io::Error) -> EnvError {
    let kind = if failure.kind() == io::ErrorKind::NotFound {
        EnvErrorKind::NotFound
    } else {
        EnvErrorKind::Unavailable
    };
    let message = failure.to_string();
    EnvError::new(kind, message).caused_by(failure)
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, unix))]
mod listing_tests;
