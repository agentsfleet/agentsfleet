//! `git`: the environment's git, run on the repository the embedder checked out.
//!
//! The repository's remote is the embedder's: it checked the repository out,
//! and the credential that fetched it never enters the environment. So a
//! subcommand that reaches a remote cannot work here, and is refused with a
//! code before anything runs. The refusal is an answer, not the boundary:
//! the boundary is the missing credential, and what the environment's network
//! reaches is its egress policy's to say.
//!
//! git runs programs of its own accord: hooks, aliases that start with `!`,
//! and commands named in configuration such as `core.fsmonitor`, set with
//! `-c` or `git config`. So a run offered `git` can run what a run
//! offered `shell` can, inside the same environment and under the same limits,
//! and nothing here tries to refuse those routes one by one.

use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;

use super::oneshot::{run_to_end, timeout_ms, timeout_of};
use super::with_environment;
use crate::tool::ToolOutput;
use crate::tools::env::{Env, Spawn};
use crate::tools::{Context, Handler, Limits, Schema, code};

/// The git the environment carries, found on its search path.
const GIT_PROGRAM: &str = "git";
/// Subcommands that reach a remote.
pub const GIT_REFUSED_SUBCOMMANDS: [&str; 5] = ["push", "fetch", "pull", "remote", "clone"];
/// git's global options that take their value as the next argument, so the
/// subcommand is found after them.
const VALUED_OPTIONS: [&str; 7] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--config-env",
    "--attr-source",
];
/// The event a refused subcommand logs under.
pub const EVENT_REFUSED: &str = "git_subcommand_refused";
/// What a refused subcommand reads back after its name.
const REACHES_REMOTE: &str = "reaches a remote, which this environment does not reach";

/// `git`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
    /// The arguments after `git`, one per element, such as
    /// `["log", "--oneline", "-5"]`.
    args: Vec<String>,
    /// How long it may run, in milliseconds; the tool's default when absent.
    #[serde(default)]
    timeout_ms: Option<u64>,
}

/// Runs git in the working directory.
#[derive(Debug, Clone, Copy)]
pub struct Git<'run> {
    env: &'run dyn Env,
    /// The directory git runs in, relative to the environment's root; the
    /// root when `None`.
    repository: Option<&'run str>,
    /// How long a command runs when the model names no timeout.
    default_timeout: Duration,
    /// Default command output budget in bytes.
    default_output_bytes: usize,
}

impl<'run> Git<'run> {
    /// git in `env`, run in `repository` when one is named: the one
    /// repository the embedder checked out. With several, or none, the model
    /// names one with `-C`.
    #[must_use]
    pub const fn new(env: &'run dyn Env, repository: Option<&'run str>) -> Self {
        Self {
            env,
            repository,
            default_timeout: Limits::DEFAULT.default_timeout,
            default_output_bytes: Limits::DEFAULT.default_output_bytes,
        }
    }

    /// The same tool, a command running for `default_timeout` when the model
    /// names no timeout.
    #[must_use]
    pub const fn with_default_timeout(mut self, default_timeout: Duration) -> Self {
        self.default_timeout = default_timeout;
        self
    }

    /// The same tool, capping default command output to `default_output_bytes`.
    #[must_use]
    pub const fn with_default_output_bytes(mut self, default_output_bytes: usize) -> Self {
        self.default_output_bytes = default_output_bytes;
        self
    }
}

impl Handler for Git<'_> {
    const NAME: &'static str = "git";
    const DESCRIPTION: &'static str = "Run git on the repository checked out in the \
        working directory and read back its output and exit code. Local commands only: push, \
        fetch, pull, remote and clone are refused, because this environment does not reach \
        the repository's remote.";
    type Arguments = Invocation;

    fn schema(&self) -> Schema {
        timeout_ms(
            Schema::of::<Invocation>(Self::DESCRIPTION),
            self.default_timeout,
        )
    }

    async fn run(&self, arguments: Invocation, context: Context<'_>) -> ToolOutput {
        let run_id = context.run_id;
        if let Some(refused) = subcommand(&arguments.args)
            .filter(|subcommand| GIT_REFUSED_SUBCOMMANDS.contains(subcommand))
        {
            let event = EVENT_REFUSED;
            let subcommand = refused;
            tracing::info!(run_id, subcommand, event);
            return ToolOutput::failed(
                code::SUBCOMMAND_NOT_ALLOWED,
                &format!("git {refused} {REACHES_REMOTE}"),
            );
        }
        let spawn = with_environment(Spawn::program(GIT_PROGRAM).args(&arguments.args));
        let spawn = match self.repository {
            Some(repository) => spawn.cwd(repository),
            None => spawn,
        };
        run_to_end(
            self.env,
            spawn,
            timeout_of(arguments.timeout_ms, self.default_timeout),
            self.default_output_bytes,
            run_id,
        )
        .await
    }
}

/// The subcommand `args` runs: the first argument that is neither one of git's
/// global options nor the value one of them takes.
pub fn subcommand(args: &[String]) -> Option<&str> {
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        if VALUED_OPTIONS.contains(&arg) {
            rest.next();
            continue;
        }
        if !arg.starts_with('-') {
            return Some(arg);
        }
    }
    None
}
