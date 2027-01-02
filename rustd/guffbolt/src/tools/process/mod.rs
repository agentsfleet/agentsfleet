//! The tools that run a process through the environment, none of which
//! starts one on the host itself.
//!
//! `run_command` executes a shell command inline if it finishes within
//! `wait_ms_before_async` (a shorter default for a declared daemon),
//! or auto-backgrounds it into [`Sessions`] and emits
//! reactive [`ProcessEvent`] notifications; `manage_process` lists, inspects,
//! feeds input to, or kills background processes. `git` runs the environment's
//! git.

use crate::tool::ToolOutput;
use crate::tools::code;
use crate::tools::env::{EnvError, Spawn};

pub mod git;
pub mod manage_process;
pub mod oneshot;
pub mod output;
pub mod run_command;
pub mod sessions;

pub use self::git::Git;
pub use self::manage_process::{ManageProcess, ManageProcessArgs, ProcessAction};
pub use self::run_command::{RunCommand, RunCommandArgs};
pub(crate) use self::sessions::kill_refused;
pub use self::sessions::{
    DaemonRecord, ProcessEvent, ProcessExitKind, ProcessExitObserver, ProcessRecord, Sessions,
};

/// The shell every command runs under.
const SHELL_PROGRAM: &str = "/bin/sh";
/// The flag that hands the shell its command.
const SHELL_COMMAND_FLAG: &str = "-c";
/// The locale every command runs in, so its output decodes as UTF-8.
const UTF8_LOCALE: &str = "C.UTF-8";
/// The pager every command is given: one that never waits for a reader.
const NO_PAGER: &str = "cat";
/// The variables every command starts with.
///
/// No pager waits on a terminal nobody reads, and no colour code reaches the
/// model.
pub const COMMAND_ENV: [(&str, &str); 9] = [
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("LANG", UTF8_LOCALE),
    ("LC_CTYPE", UTF8_LOCALE),
    ("LC_ALL", UTF8_LOCALE),
    ("COLORTERM", ""),
    ("PAGER", NO_PAGER),
    ("GIT_PAGER", NO_PAGER),
    ("GH_PAGER", NO_PAGER),
];

/// `script` as the shell runs it: `sh -c script`, at the root, with
/// [`COMMAND_ENV`].
fn command(script: &str) -> Spawn {
    with_environment(
        Spawn::program(SHELL_PROGRAM)
            .arg(SHELL_COMMAND_FLAG)
            .arg(script),
    )
}

/// `spawn` with [`COMMAND_ENV`] set.
fn with_environment(spawn: Spawn) -> Spawn {
    COMMAND_ENV
        .into_iter()
        .fold(spawn, |spawn, (key, value)| spawn.env(key, value))
}

/// What a call reads back when the environment failed it: it could not be
/// reached or would not do it, in its own words.
pub(super) fn unavailable(failure: &EnvError) -> ToolOutput {
    ToolOutput::failed(code::SANDBOX_UNAVAILABLE, failure.message())
}

/// A span in whole milliseconds, saturated rather than wrapped.
pub(crate) fn saturating_millis(span: std::time::Duration) -> u64 {
    u64::try_from(span.as_millis()).unwrap_or(u64::MAX)
}
