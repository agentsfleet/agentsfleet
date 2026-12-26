//! Every long-lived task, and the promise that none outlives what it reads.
//!
//! # Invariant C2, and why it needs a type
//!
//! Stop, then join, THEN drop. Nothing shared may be freed while a task that
//! touches it can still run — a pool closed while a sweeper still holds a
//! connection is a use-after-free in a language that was supposed to have
//! made that unwritable, because the unsafety moved from memory into
//! lifetimes of tasks.
//!
//! Rust does not enforce it for `tokio::spawn`: a spawned task is detached and
//! outlives its spawner by default, and nothing warns you. So the ordering
//! becomes a type — [`Supervisor`] owns every handle, and the only way to get
//! at what a task borrowed is to go through a shutdown that joined it.
//!
//! # A sequence, not shutdown flags
//!
//! A signal arriving DURING boot must not kill the background stack while the
//! server may still come up and briefly serve. "The server stopped" and "the
//! signal arrived" do not race here, because they are statements in order:
//! await the server's own graceful shutdown, and only then cancel the
//! supervisor. A signal during boot leaves this token untouched, the server
//! comes up, stops immediately because its shutdown future has already
//! resolved, and the background stack is cancelled after. No shared mutable
//! state, and the ordering is readable in the function that performs it.
//!
//! # Why the token rather than a shared bool
//!
//! [`CancellationToken`] is edge-triggered: `cancelled().await` wakes the
//! instant it fires, where a polled flag pays its polling interval on every
//! shutdown, on every task. It also composes — a task selecting over its
//! own I/O and `cancelled()` is interrupted mid-read, which is what Dimension
//! 7.5 asks to be PROVEN rather than assumed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Shared wall-clock shutdown deadline for all supervised tasks once cancelled,
/// when `[server] background_task_join_timeout_seconds` names nothing else.
///
/// A deadline at the call site, per Invariant 4, and it exists because the
/// alternative is worse: a task that ignores its token would hang shutdown
/// forever, and an operator would see a process that will not die rather than
/// a line naming the task that would not stop.
// limit: DM08
pub const JOIN_TIMEOUT: Duration = Duration::from_secs(10);

/// The supervised-task boundary's three stable event names.
///
/// One spelling each, because a log pipeline selects on these strings and a
/// second spelling of a terminal event is a silently missing alert. `FAILED`
/// covers both terminal failures — a panic and a join timeout — which is why
/// it appears twice below and why the `reason` field, not the event name,
/// distinguishes them.
const EVENT_STARTED: &str = "supervised_task_started";
const EVENT_COMPLETED: &str = "supervised_task_completed";
const EVENT_FAILED: &str = "supervised_task_failed";

/// Correlates task lifecycle events across every supervisor in the process.
static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(0);

/// One supervised task.
#[derive(Debug)]
struct Supervised {
    /// Correlates this task's started record with exactly one terminal record.
    task_id: u64,
    /// What it is, for the line that names it if it will not stop.
    name: &'static str,
    /// When its started event was emitted, for every terminal event's timing.
    started: Instant,
    handle: JoinHandle<()>,
}

/// What a shutdown did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ShutdownReport {
    /// Tasks that stopped and were joined, in the order they were spawned.
    pub joined: Vec<&'static str>,
    /// Tasks still running when the join timeout expired.
    ///
    /// Non-empty means a task is not selecting over its cancellation token —
    /// a bug in that task, and the report names it rather than leaving an
    /// operator with a process that will not exit.
    pub abandoned: Vec<&'static str>,
    /// Tasks that ended by panicking.
    pub panicked: Vec<&'static str>,
}

impl ShutdownReport {
    /// Whether every task stopped when it was asked to.
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        self.abandoned.is_empty() && self.panicked.is_empty()
    }
}

/// Owns every long-lived task and the token they stop on.
#[derive(Debug)]
pub struct Supervisor {
    token: CancellationToken,
    tasks: Vec<Supervised>,
    /// Shared wall-clock budget for all supervised tasks to stop once cancelled.
    join_timeout: Duration,
}

impl Supervisor {
    /// A supervisor with nothing running.
    #[must_use]
    pub fn new() -> Self {
        Self {
            token: CancellationToken::new(),
            tasks: Vec::new(),
            join_timeout: JOIN_TIMEOUT,
        }
    }

    /// Sets the shared shutdown deadline `timeout` across all supervised tasks, in place of [`JOIN_TIMEOUT`].
    #[must_use]
    pub const fn with_join_timeout(mut self, timeout: Duration) -> Self {
        self.join_timeout = timeout;
        self
    }

    /// Shared wall-clock budget for all supervised tasks to stop once cancelled.
    #[must_use]
    pub const fn join_timeout(&self) -> Duration {
        self.join_timeout
    }

    /// The token supervised tasks stop on.
    ///
    /// Handed out so a task that owns I/O can select over it directly. A task
    /// that only polls it between iterations is not cancellable mid-read,
    /// which is the failure the supervisor tests exist to catch.
    #[must_use]
    pub fn token(&self) -> CancellationToken {
        self.token.clone()
    }

    /// Spawns `task` under this supervisor, handing it a cancellation token.
    ///
    /// The token is a parameter rather than something the task reaches for,
    /// so a task that forgot to take one does not compile into the inventory.
    pub fn spawn<F>(&mut self, name: &'static str, task: impl FnOnce(CancellationToken) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let started = Instant::now();
        let task_id = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
        {
            let (task, event, message) = (
                &name,
                &EVENT_STARTED,
                format_args!("supervised task started"),
            );
            tracing::info!(message, task_id, task, event);
        };
        self.tasks.push(Supervised {
            task_id,
            name,
            started,
            handle: tokio::spawn(task(self.token.clone())),
        });
    }

    /// Every task currently supervised, in the order they were spawned.
    ///
    /// The inventory the supervisor tests ask to be complete. Exposed so the check
    /// is a test over the running process rather than a list in a document
    /// that drifts from it.
    #[must_use]
    pub fn inventory(&self) -> Vec<&'static str> {
        self.tasks.iter().map(|task| task.name).collect()
    }

    /// Cancels every task and waits for each to stop.
    ///
    /// Consumes the supervisor, which is the point: whatever these tasks
    /// borrowed cannot be dropped until this returns, because the caller has
    /// to sequence it after.
    pub async fn shutdown(self) -> ShutdownReport {
        let count = self.tasks.len();
        {
            let (tasks, event, message) = (
                &count,
                &"supervised_tasks_cancelling",
                format_args!("cancelling supervised tasks"),
            );
            tracing::info!(message, tasks, event);
        };
        self.token.cancel();

        // All supervised tasks were cancelled together above and are already
        // winding down concurrently, so every handle shares one wall-clock
        // deadline instead of stacking `join_timeout` per task. `timeout_at`
        // polls the handle before checking the deadline, so a task that
        // already finished while an earlier task timed out still records as
        // joined, while another hung task times out immediately.
        let deadline = tokio::time::Instant::now() + self.join_timeout;
        let timeout = self.join_timeout;
        let mut report = ShutdownReport::default();
        for task in self.tasks {
            settle_at(task, deadline, timeout, &mut report).await;
        }
        report
    }
}

async fn settle_at(
    task: Supervised,
    deadline: tokio::time::Instant,
    timeout: Duration,
    report: &mut ShutdownReport,
) {
    let Supervised {
        task_id,
        name,
        started,
        handle,
    } = task;
    match tokio::time::timeout_at(deadline, handle).await {
        Ok(Ok(())) => completed(task_id, name, started, report),
        Ok(Err(_panicked)) => panicked(task_id, name, started, report),
        Err(_elapsed) => timed_out(task_id, name, started, timeout, report),
    }
}

fn completed(task_id: u64, name: &'static str, started: Instant, report: &mut ShutdownReport) {
    let duration_ms = started.elapsed().as_millis();
    {
        let (task, event, message) = (
            &name,
            &EVENT_COMPLETED,
            format_args!("supervised task completed"),
        );
        tracing::info!(message, task_id, task, duration_ms, event);
    };
    report.joined.push(name);
}

fn panicked(task_id: u64, name: &'static str, started: Instant, report: &mut ShutdownReport) {
    let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
    let duration_ms = started.elapsed().as_millis();
    {
        let (task, reason, event, message) = (
            &name,
            &"panicked",
            &EVENT_FAILED,
            format_args!("supervised task panicked"),
        );
        tracing::error!(
            message,
            error_code,
            task_id,
            task,
            duration_ms,
            reason,
            event
        );
    };
    report.panicked.push(name);
}

fn timed_out(
    task_id: u64,
    name: &'static str,
    started: Instant,
    timeout: Duration,
    report: &mut ShutdownReport,
) {
    let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
    let timeout_ms = timeout.as_millis();
    let duration_ms = started.elapsed().as_millis();
    {
        let (task, reason, event, message) = (
            &name,
            &"join_timeout",
            &EVENT_FAILED,
            format_args!(
                "supervised task did not stop when cancelled — it is not selecting over its cancellation token"
            ),
        );
        tracing::error!(
            message,
            error_code,
            task_id,
            task,
            timeout_ms,
            duration_ms,
            reason,
            event
        );
    };
    report.abandoned.push(name);
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
