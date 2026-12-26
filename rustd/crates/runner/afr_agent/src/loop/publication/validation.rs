//! The command that proves a change before it is published: run in the
//! checkout, held to the working time its run has left, and read back the way
//! any command is, its middle cut and marked.

use std::time::Duration;

use afr_guest_client::GuestAgent;
use afr_tools::{SandboxEnv, ToolErrorCode};
use guffbolt::ToolOutput;
use guffbolt::tools::env::{Ending, Env as _, Spawn};
use guffbolt::tools::process::output::{Collected, DEFAULT_BYTES, status, with_line};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{Invocation, failed, interrupted, lost};

/// Runs `input`'s command in `repository` for at most the time it names and
/// never past `left`, and answers what it printed once it succeeds.
pub(super) async fn validate(
    agent: &dyn GuestAgent,
    repository: &str,
    input: &Invocation,
    left: Duration,
    stop: &CancellationToken,
) -> Result<String, ToolOutput> {
    // The arguments were refused unless they name a program.
    let program = input.validation.first().map_or("", String::as_str);
    let args = input.validation.iter().skip(1);
    let asked = input
        .timeout_seconds
        .map(|seconds| Duration::from_secs(u64::from(seconds)))
        .filter(|asked| *asked < left);
    let limit = asked.unwrap_or(left);
    let env = SandboxEnv::new(agent);
    let command = Spawn::program(program)
        .args(args)
        .cwd(repository)
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("LANG", "C.UTF-8")
        .timeout(limit);
    let mut process = env.spawn(&command).await.map_err(|source| {
        failed(
            ToolErrorCode::SandboxUnavailable,
            "The validation command could not be started in the task's workspace, so nothing was published.",
            source,
        )
    })?;
    let mut output = Collected::default();
    let deadline = Instant::now() + limit + env.ending_grace();
    let ending = tokio::select! {
        biased;
        () = stop.cancelled() => {
            let _killed = env.kill(process.id).await;
            return Err(interrupted());
        }
        ending = output.until(&mut process, deadline) => ending,
    };
    let printed = output.text(DEFAULT_BYTES);
    match ending {
        Some(Ending::Exited(0)) => Ok(printed),
        // The guest ends the command at its limit; one it never answers for
        // is given up, which ends its link rather than wait on it again.
        None | Some(Ending::TimedOut) => {
            process.events.disconnect();
            let said = late(asked, left);
            Err(ToolOutput::failed(
                ToolErrorCode::TimedOut,
                &with_line(said, &printed),
            ))
        }
        Some(Ending::Interrupted) => Err(lost()),
        Some(ending) => {
            let said = format!(
                "Validation failed, so nothing was published. {}.",
                status(ending)
            );
            Err(super::refused(&with_line(said, &printed)))
        }
    }
}

/// Why a command still running was ended: the time it was `asked` for, or all
/// the working time the run had `left`.
fn late(asked: Option<Duration>, left: Duration) -> String {
    asked.map_or_else(
        || {
            format!(
                "Validation was still running when this run's working time ended, so it was stopped and nothing was published. It had {} seconds. Ask for the publication at the start of the task's next run, or give a shorter command.",
                left.as_secs()
            )
        },
        |asked| {
            format!(
                "Validation was still running after the {} seconds it was given, so it was stopped and nothing was published.",
                asked.as_secs()
            )
        },
    )
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;
