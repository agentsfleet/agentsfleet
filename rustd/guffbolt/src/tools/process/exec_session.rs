//! `exec_command` and `write_stdin`: a process the model keeps across calls.
//!
//! Both run on the environment: `exec_command` starts `sh -c cmd`
//! and answers what arrived before its yield passed, leaving the process open
//! in the run's [`Sessions`] under the id the environment gave it; `write_stdin`
//! queues bytes to that process and yields the same way. A process that ended
//! leaves the registry with the answer that reports it, and the run's end
//! closes the rest. On a pseudo-terminal when the model asks for one, pipes
//! otherwise.

use std::time::Duration;

use bytes::Bytes;
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::time::Instant;

use super::output::{self, Collected};
use super::sessions::Sessions;
use super::{command, oneshot, saturating_millis, unavailable};
use crate::tool::ToolOutput;
use crate::tools::env::{Ending, Env, ProcessId, Spawn};
use crate::tools::files::failed;
use crate::tools::{Context, Handler, Limits, Schema, code};

/// How long a call waits when the model names no yield, held between the
/// tool's shortest and longest
/// ([`Limits::min_yield`](crate::tools::Limits::min_yield) and
/// [`Limits::max_yield`](crate::tools::Limits::max_yield)).
pub const YIELD_DEFAULT: Duration = Duration::from_secs(10);
/// The shortest an empty write waits, so polling a session is never a busy
/// loop.
pub const EMPTY_WRITE_YIELD_MIN: Duration = Duration::from_secs(5);
/// What a call naming no open session reads back after its id.
const NOT_OPEN: &str = "is not an open session";
/// What a write that found no process reads before the session's state: the
/// process had ended, and its ending follows.
pub const WRITE_UNDELIVERED: &str =
    "the write was not delivered: the process had already ended, and its ending follows";
/// What a write the process would not take reads before the session's state.
/// The environment's own sentence stays on the host: it is the
/// environment's to write, and the model's budget does not cover it.
pub const INPUT_REFUSED: &str =
    "the write was not taken: the process closed its input, or has not read what it was sent";
/// The event a write the process would not take logs under.
const EVENT_WRITE_REFUSED: &str = "exec_session_write_refused";

/// `exec_command`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Open {
    /// The command, as `sh -c` runs it.
    cmd: String,
    /// The directory to run it in, relative to the working directory; the
    /// working directory itself when absent.
    #[serde(default)]
    workdir: Option<String>,
    /// Whether to run it on a pseudo-terminal, for a program that needs one;
    /// pipes when absent.
    #[serde(default)]
    tty: bool,
    /// How long to wait for output before answering, in milliseconds.
    #[serde(default)]
    yield_time_ms: Option<u64>,
    /// The most output tokens to read back: 10000 when absent, at most
    /// 262144.
    #[serde(default)]
    max_output_tokens: Option<usize>,
}

/// `write_stdin`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// The session id an earlier `exec_command` answered with.
    session_id: u64,
    /// What to write to the process's input; empty to only read what arrived.
    #[serde(default)]
    chars: String,
    /// How long to wait for output before answering, in milliseconds.
    #[serde(default)]
    yield_time_ms: Option<u64>,
    /// The most output tokens to read back: 10000 when absent, at most
    /// 262144.
    #[serde(default)]
    max_output_tokens: Option<usize>,
}

/// The environment a session's process runs in, and the sessions the run
/// keeps open across calls: what `exec_command` and `write_stdin` share.
#[derive(Debug, Clone, Copy)]
struct Held<'run> {
    env: &'run dyn Env,
    sessions: &'run Sessions,
    limits: Limits,
}

impl<'run> Held<'run> {
    const fn new(env: &'run dyn Env, sessions: &'run Sessions) -> Self {
        Self {
            env,
            sessions,
            limits: Limits::DEFAULT,
        }
    }

    fn deadline(self, asked: Option<u64>, floor: Duration) -> Instant {
        let lim = self.limits;
        Instant::now() + yield_of(asked, lim.default_yield, floor, lim.max_yield)
    }

    /// `schema` with its `yield_time_ms` argument stating this tool's
    /// default and bounds, and `then` after them.
    fn told(self, schema: Schema, then: &str) -> Schema {
        let (min, max) = (self.limits.min_yield, self.limits.max_yield);
        let default = saturating_millis(yield_of(None, self.limits.default_yield, min, max));
        let (min, max) = (saturating_millis(min.min(max)), saturating_millis(max));
        schema.with_argument(
            "yield_time_ms",
            format!(
                "How long to wait for output before answering, in milliseconds: {default} \
                 when absent, between {min} and {max}{then}."
            ),
        )
    }

    fn reply(
        self,
        run_id: &str,
        id: ProcessId,
        collected: &Collected,
        ended: Option<Ending>,
        max_output_tokens: Option<usize>,
        refused: Option<&str>,
    ) -> ToolOutput {
        let budget = output::budget_with_default(
            max_output_tokens,
            self.env.edge_bytes(),
            self.limits.default_output_bytes,
        );
        let state = ended.map_or_else(
            || format!("{} {}", output::RUNNING, id.get()),
            |ending| {
                if ending == Ending::OutOfMemory {
                    oneshot::out_of_memory(run_id);
                }
                self.sessions.close(id, ending);
                output::status(ending)
            },
        );
        let mut text = collected.text(budget);
        if let Some(why) = refused {
            text = output::with_line(text, why);
        }
        let mut answered = ToolOutput::succeeded(output::with_line(text, &state));
        answered.exit_code = ended.and_then(Ending::exit_code);
        answered.error_code = ended.and_then(output::error_code);
        answered
    }
}

/// Opens a session.
#[derive(Debug, Clone, Copy)]
pub struct ExecCommand<'run>(Held<'run>);

impl<'run> ExecCommand<'run> {
    /// The tool, starting processes in `env` and keeping them in `sessions`.
    #[must_use]
    pub const fn new(env: &'run dyn Env, sessions: &'run Sessions) -> Self {
        Self(Held::new(env, sessions))
    }

    /// The same tool, a call waiting at least `min` and at most `max` for
    /// output; `max` wins where the two cross.
    #[must_use]
    pub const fn with_yields(mut self, min: Duration, max: Duration) -> Self {
        self.0.limits.min_yield = min;
        self.0.limits.max_yield = max;
        self
    }

    /// Applies full yield and default output bounds from `limits`.
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.0.limits = limits;
        self
    }
}

impl Handler for ExecCommand<'_> {
    const NAME: &'static str = "exec_command";
    const DESCRIPTION: &'static str = "Start a shell command in the working directory and keep it \
        running across calls. Answers with the output that arrived within yield_time_ms and, \
        while the process runs, its session ID; use write_stdin to send it input or read more. \
        The session ends when the process exits or the run ends.";
    type Arguments = Open;

    fn schema(&self) -> Schema {
        self.0.told(Schema::of::<Open>(Self::DESCRIPTION), "")
    }

    async fn run(&self, arguments: Open, context: Context<'_>) -> ToolOutput {
        let held = self.0;
        let slot = held.sessions.make_room(held.env).await;
        let process = match held.env.spawn(&spawn_of(&arguments)).await {
            Ok(process) => process,
            Err(failure) => return failed(&failure),
        };
        let id = process.id;
        let shared = held.sessions.open(slot, process);
        let mut process = shared.lock().await;
        let mut collected = Collected::default();
        let deadline = held.deadline(arguments.yield_time_ms, held.limits.min_yield);
        let ended = collected.until(&mut process, deadline).await;
        held.reply(
            context.run_id,
            id,
            &collected,
            ended,
            arguments.max_output_tokens,
            None,
        )
    }
}

/// Feeds a session.
#[derive(Debug, Clone, Copy)]
pub struct WriteStdin<'run>(Held<'run>);

impl<'run> WriteStdin<'run> {
    /// The tool, writing to the processes `sessions` keeps in `env`.
    #[must_use]
    pub const fn new(env: &'run dyn Env, sessions: &'run Sessions) -> Self {
        Self(Held::new(env, sessions))
    }

    /// The same tool, a call waiting at least `min` and at most `max` for
    /// output; `max` wins where the two cross.
    #[must_use]
    pub const fn with_yields(mut self, min: Duration, max: Duration) -> Self {
        self.0.limits.min_yield = min;
        self.0.limits.max_yield = max;
        self
    }

    /// Applies full yield and default output bounds from `limits`.
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.0.limits = limits;
        self
    }
}

impl Handler for WriteStdin<'_> {
    const NAME: &'static str = "write_stdin";
    const DESCRIPTION: &'static str = "Write to a session exec_command started and read back \
        what it printed within yield_time_ms. Send empty chars to only read. Answers the exit \
        code once the process has ended.";
    type Arguments = Input;

    fn schema(&self) -> Schema {
        let lim = self.0.limits;
        let empty = saturating_millis(lim.min_empty_stdin_yield.min(lim.max_yield));
        let then = format!("; an empty write waits at least {empty}");
        self.0.told(Schema::of::<Input>(Self::DESCRIPTION), &then)
    }

    async fn run(&self, arguments: Input, context: Context<'_>) -> ToolOutput {
        let held = self.0;
        let id = ProcessId::new(arguments.session_id);
        let Some(shared) = held.sessions.get(id) else {
            return not_open(id);
        };
        let mut process = shared.lock().await;
        let mut collected = Collected::default();
        let mut refused: Option<&'static str> = None;
        let ended = if let Some(ending) = collected.arrived(&mut process) {
            Some(ending)
        } else {
            let floor = if arguments.chars.is_empty() {
                held.limits.min_empty_stdin_yield
            } else {
                match held.env.write(id, Bytes::from(arguments.chars)).await {
                    Ok(()) => held.limits.min_yield,
                    Err(failure) if failure.is_unknown_process() => {
                        refused = Some(WRITE_UNDELIVERED);
                        held.limits.min_yield
                    }
                    Err(failure) if failure.is_input_refused() => {
                        let session_id = id.get();
                        let event = EVENT_WRITE_REFUSED;
                        tracing::debug!(session_id, event);
                        refused = Some(INPUT_REFUSED);
                        held.limits.min_yield
                    }
                    Err(failure) => return unavailable(&failure),
                }
            };
            let deadline = held.deadline(arguments.yield_time_ms, floor);
            collected.until(&mut process, deadline).await
        };
        held.reply(
            context.run_id,
            id,
            &collected,
            ended,
            arguments.max_output_tokens,
            refused,
        )
    }
}

/// The process `open` asks for.
fn spawn_of(open: &Open) -> Spawn {
    let spawn = command(&open.cmd);
    let spawn = match &open.workdir {
        Some(workdir) => spawn.cwd(workdir),
        None => spawn,
    };
    if open.tty { spawn.terminal() } else { spawn }
}

/// How long a call waits: what the model asked, or `default`, held between
/// `floor` and `max`; `max` wins where the two cross.
fn yield_of(asked: Option<u64>, default: Duration, floor: Duration, max: Duration) -> Duration {
    asked
        .map_or(default, Duration::from_millis)
        .clamp(floor.min(max), max)
}

/// What a call naming session `id`, which is not open, reads back.
fn not_open(id: ProcessId) -> ToolOutput {
    ToolOutput::failed(
        code::SESSION_NOT_FOUND,
        &format!("session {} {NOT_OPEN}", id.get()),
    )
}
