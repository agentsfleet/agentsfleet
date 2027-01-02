//! `run_command`: unified shell execution with automatic backgrounding and
//! reactive `ProcessEvent` notifications.

use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use tokio::time::Instant;

use super::output::{self, Collected};
use super::sessions::Sessions;
use super::{command, oneshot, saturating_millis};
use crate::tool::ToolOutput;
use crate::tools::env::{Ending, Env, Process, Spawn};
use crate::tools::files::failed;
use crate::tools::{Context, Handler, Limits, Schema};

/// Default inline wait before a still-running command auto-backgrounds.
// limit: TL02
pub const DEFAULT_WAIT_BEFORE_ASYNC: Duration = Duration::from_secs(5);
/// A declared server should hand control back promptly for a readiness probe.
// limit: TL02
pub const DEFAULT_DAEMON_WAIT: Duration = Duration::from_millis(100);
/// Default stall notification delay for non-daemon background processes.
// limit: TL02
pub const DEFAULT_NOTIFICATION_TIMEOUT: Duration = Duration::from_secs(60);

/// `run_command` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunCommandArgs {
    /// Shell command executed via `/bin/sh -c`.
    command_line: String,
    /// Working directory relative to the root working directory.
    #[serde(default)]
    cwd: Option<String>,
    /// Milliseconds to wait for inline completion before auto-backgrounding.
    #[serde(default)]
    wait_ms_before_async: Option<u64>,
    /// Optional milliseconds after auto-backgrounding before pushing a
    /// `StillRunning` notification (suppressed when `daemon` is true).
    #[serde(default)]
    notification_timeout_ms: Option<u64>,
    /// Whether this command is a long-running background server (suppresses
    /// stall alerts and allows mid-run checkpoints).
    #[serde(default)]
    daemon: bool,
    /// Whether to allocate a pseudo-terminal instead of pipes.
    #[serde(default)]
    tty: bool,
    /// Maximum output tokens returned inline (default 10000).
    #[serde(default)]
    max_output_tokens: Option<usize>,
}

/// Runs a shell command inline if fast, or auto-backgrounds it into [`Sessions`].
#[derive(Debug, Clone, Copy)]
pub struct RunCommand<'run> {
    env: &'run dyn Env,
    sessions: &'run Sessions,
    max_wait: Duration,
}

impl<'run> RunCommand<'run> {
    /// Builds `run_command` over `env` and `sessions`.
    #[must_use]
    pub const fn new(env: &'run dyn Env, sessions: &'run Sessions) -> Self {
        Self {
            env,
            sessions,
            max_wait: Limits::DEFAULT.max_yield,
        }
    }

    /// Sets the upper bound on `wait_ms_before_async`.
    #[must_use]
    pub const fn with_max_wait(mut self, max_wait: Duration) -> Self {
        self.max_wait = max_wait;
        self
    }
}

impl Handler for RunCommand<'_> {
    const NAME: &'static str = "run_command";
    const DESCRIPTION: &'static str = "Execute a shell command in the working directory. Commands \
        that finish within wait_ms_before_async return their output and exit code inline. \
        Commands still running after wait_ms_before_async continue in the background and return a \
        process_id; the runtime pushes ProcessEvent notifications when they stall or exit so \
        you do not need to poll manage_process(status). Set daemon=true for long-running servers.";
    const GUIDANCE: &'static str = "Wait for reactive ProcessEvent notifications after a command \
        auto-backgrounds instead of polling manage_process(status) in a loop. Never fabricate a \
        process_id or exit code not present in tool output.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"command_line":"cargo test","wait_ms_before_async":5000,"notification_timeout_ms":60000}"#,
        r#"{"command_line":"npm run dev","wait_ms_before_async":2000,"daemon":true}"#,
    ];
    type Arguments = RunCommandArgs;

    fn schema(&self) -> Schema {
        let default_ms = saturating_millis(DEFAULT_WAIT_BEFORE_ASYNC.min(self.max_wait));
        let daemon_ms = saturating_millis(DEFAULT_DAEMON_WAIT.min(self.max_wait));
        let max_ms = saturating_millis(self.max_wait);
        Schema::of::<RunCommandArgs>(Self::DESCRIPTION).with_argument(
            "wait_ms_before_async",
            format!(
                "Milliseconds to wait for inline completion before auto-backgrounding: \
                 {default_ms} when absent, up to {max_ms}. With daemon=true the default is {daemon_ms} ms. Probe readiness before using a server."
            ),
        )
    }

    async fn run(&self, arguments: RunCommandArgs, context: Context<'_>) -> ToolOutput {
        let slot = self.sessions.make_room(self.env).await;
        let spawn = build_spawn(&arguments);
        let process = match self.env.spawn(&spawn).await {
            Ok(process) => process,
            Err(failure) => return failed(&failure),
        };
        let id = process.id;
        let edge_bytes = self.env.edge_bytes();
        self.sessions.register_starting(
            slot,
            id,
            &arguments.command_line,
            arguments.daemon,
            edge_bytes,
        );

        let notification_timeout = (!arguments.daemon).then(|| {
            arguments
                .notification_timeout_ms
                .map_or(DEFAULT_NOTIFICATION_TIMEOUT, Duration::from_millis)
                .min(oneshot::TIMEOUT_MAX)
        });
        let mut inline = Inline {
            sessions: self.sessions,
            process: Some(process),
            collected: Collected::default(),
            notification_timeout,
        };
        let wait = wait_duration(&arguments, self.max_wait);
        let started = Instant::now();
        let ended = inline.until(started + wait).await;
        log_wait(
            context.run_id,
            &arguments,
            wait,
            started.elapsed(),
            ended.is_none(),
        );
        let budget = output::budget(arguments.max_output_tokens, edge_bytes);

        if let Some(ending) = ended {
            inline.process = None;
            self.sessions.finish_inline(id);
            return inline_reply(context.run_id, &inline.collected, ending, budget);
        }
        let initial_text = inline.collected.text(budget);
        drop(inline);

        let status_line = if arguments.daemon {
            format!(
                "Process running in background with process_id {} (daemon=true). \
                 Proceed immediately with your next tool calls — daemons suppress stall alerts \
                 and only emit a ProcessEvent if they exit.",
                id.get()
            )
        } else {
            format!(
                "Process running in background with process_id {}. \
                 Wait for ProcessEvent notifications instead of polling manage_process(status).",
                id.get()
            )
        };
        ToolOutput::succeeded(output::with_line(initial_text, &status_line))
    }
}

/// A command in its inline wait. Dropped with the process still running, once
/// the wait is over or because a stop dropped the call, it hands the process to
/// the background, so its end is always heard.
struct Inline<'run> {
    sessions: &'run Sessions,
    /// The process, until it ends inline.
    process: Option<Process>,
    collected: Collected,
    notification_timeout: Option<Duration>,
}

impl Inline<'_> {
    /// Waits for the process to end, until `deadline`.
    async fn until(&mut self, deadline: Instant) -> Option<Ending> {
        let process = self.process.as_mut()?;
        self.collected.until(process, deadline).await
    }
}

impl Drop for Inline<'_> {
    fn drop(&mut self) {
        // With the runtime gone there is nothing left to watch it.
        if let Some(process) = self.process.take()
            && tokio::runtime::Handle::try_current().is_ok()
        {
            let (id, said) = (process.id, self.collected.raw_bytes());
            let timeout = self.notification_timeout;
            self.sessions.promote_background(id, process, said, timeout);
        }
    }
}

fn build_spawn(args: &RunCommandArgs) -> Spawn {
    let mut spawn = command(&args.command_line);
    if let Some(cwd) = &args.cwd {
        spawn = spawn.cwd(cwd);
    }
    if args.tty {
        spawn = spawn.terminal();
    }
    if args.daemon {
        spawn = spawn.daemon();
    }
    spawn
}

fn wait_duration(args: &RunCommandArgs, max_wait: Duration) -> Duration {
    let default = if args.daemon {
        DEFAULT_DAEMON_WAIT
    } else {
        DEFAULT_WAIT_BEFORE_ASYNC
    };
    args.wait_ms_before_async
        .map_or(default, Duration::from_millis)
        .min(max_wait)
}

fn log_wait(
    run_id: &str,
    args: &RunCommandArgs,
    wait: Duration,
    elapsed: Duration,
    backgrounded: bool,
) {
    let daemon = args.daemon;
    let explicit_wait = args.wait_ms_before_async.is_some();
    let budget_ms = saturating_millis(wait);
    let wait_ms = saturating_millis(elapsed);
    tracing::info!(
        event = "command_inline_wait_measured",
        run_id,
        daemon,
        explicit_wait,
        budget_ms,
        wait_ms,
        backgrounded
    );
}

fn inline_reply(run_id: &str, collected: &Collected, ending: Ending, budget: usize) -> ToolOutput {
    if ending == Ending::OutOfMemory {
        oneshot::out_of_memory(run_id);
    }
    let text = collected.text(budget);
    let text = match ending {
        Ending::Exited(0) => text,
        _ => output::with_line(text, &output::status(ending)),
    };
    let mut answered = ToolOutput::succeeded(text);
    answered.exit_code = ending.exit_code();
    answered.error_code = output::error_code(ending);
    answered
}
