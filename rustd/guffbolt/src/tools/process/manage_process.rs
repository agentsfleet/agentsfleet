//! `manage_process`: inspect, feed input to, or terminate background processes.

use std::borrow::Cow;

use bytes::Bytes;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::sessions::{ProcessExitKind, ProcessRecord, Sessions};
use super::unavailable;
use crate::tool::ToolOutput;
use crate::tools::env::{Ending, Env, ProcessId};
use crate::tools::{Context, Handler, code};

/// Maximum output tail bytes returned by `manage_process(status)`.
const STATUS_TAIL_BYTES: usize = 16 * 1024;
/// Message returned when a running process refuses input.
pub const INPUT_REFUSED: &str =
    "the write was not taken: the process closed its input, or has not read what it was sent";
/// Event logged when writing to a running process is refused.
const EVENT_WRITE_REFUSED: &str = "exec_session_write_refused";
/// Hint appended when `status` is polled repeatedly without intervening events.
const POLL_HINT: &str = "No new output or events have arrived since your last status check. \
    Stop polling manage_process(status) and wait for the ProcessEvent push notification.";

/// Operation requested on `manage_process`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProcessAction {
    /// List all tracked running and recently exited background processes.
    List,
    /// Inspect status and recent output tail for one `process_id`.
    Status,
    /// Write `input` bytes to a running `process_id`'s standard input.
    SendInput,
    /// Terminate `process_id` and its entire sub-cgroup tree.
    Kill,
}

/// `manage_process` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManageProcessArgs {
    /// Action to perform: `list`, `status`, `send_input`, or `kill`.
    action: ProcessAction,
    /// Target `process_id` returned by an earlier `run_command` call.
    /// Required for `status`, `send_input`, and `kill`.
    #[serde(default)]
    process_id: Option<u64>,
    /// Input text to write to standard input. Required for `send_input`.
    #[serde(default)]
    input: Option<String>,
}

/// Controls background processes tracked in [`Sessions`].
#[derive(Debug, Clone, Copy)]
pub struct ManageProcess<'run> {
    env: &'run dyn Env,
    sessions: &'run Sessions,
}

impl<'run> ManageProcess<'run> {
    /// Builds `manage_process` over `env` and `sessions`.
    #[must_use]
    pub const fn new(env: &'run dyn Env, sessions: &'run Sessions) -> Self {
        Self { env, sessions }
    }
}

#[derive(Serialize)]
struct ListEntry<'a> {
    process_id: u64,
    status: &'static str,
    daemon: bool,
    elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    command_line: &'a str,
}

#[derive(Serialize)]
struct StatusView<'a> {
    process_id: u64,
    status: &'static str,
    daemon: bool,
    elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    command_line: &'a str,
    output_tail: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'static str>,
}

impl Handler for ManageProcess<'_> {
    const NAME: &'static str = "manage_process";
    const DESCRIPTION: &'static str = "Inspect, feed input to, or kill background processes \
        started by run_command. Use action='list' to view processes, 'status' to read a \
        process's state and tail, 'send_input' to deliver stdin, or 'kill' to terminate its \
        entire process tree.";
    const GUIDANCE: &'static str = "Only pass a process_id returned by run_command or \
        manage_process(list). Do not poll manage_process(status) in a tight loop; rely on \
        pushed ProcessEvent notifications.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"action":"list"}"#,
        r#"{"action":"status","process_id":1}"#,
        r#"{"action":"kill","process_id":1}"#,
    ];
    type Arguments = ManageProcessArgs;

    async fn run(&self, arguments: ManageProcessArgs, _context: Context<'_>) -> ToolOutput {
        match arguments.action {
            ProcessAction::List => self.handle_list(),
            ProcessAction::Status => self.handle_status(arguments.process_id),
            ProcessAction::SendInput => {
                self.handle_send_input(arguments.process_id, arguments.input)
                    .await
            }
            ProcessAction::Kill => self.handle_kill(arguments.process_id).await,
        }
    }
}

impl ManageProcess<'_> {
    fn handle_list(&self) -> ToolOutput {
        let records = self.sessions.list();
        let entries: Vec<ListEntry<'_>> = records
            .iter()
            .map(|r| ListEntry {
                process_id: r.process_id.get(),
                status: status_label(r),
                daemon: r.daemon,
                elapsed_ms: r.elapsed_ms,
                exit_code: r.exit_code,
                command_line: &r.command_line,
            })
            .collect();
        let body = serde_json::json!({ "processes": entries }).to_string();
        ToolOutput::succeeded(body)
    }

    fn handle_status(&self, process_id: Option<u64>) -> ToolOutput {
        let Some(raw) = process_id else {
            return ToolOutput::failed(
                code::INVALID_ARGUMENTS,
                "process_id is required for status",
            );
        };
        let id = ProcessId::new(raw);
        let Some(record) = self.sessions.status(id, STATUS_TAIL_BYTES) else {
            return not_found(id);
        };
        let hint = (record.running && record.status_polls_since_event >= 2).then_some(POLL_HINT);
        let view = StatusView {
            process_id: record.process_id.get(),
            status: status_label(&record),
            daemon: record.daemon,
            elapsed_ms: record.elapsed_ms,
            exit_code: record.exit_code,
            command_line: &record.command_line,
            output_tail: &record.output_tail,
            hint,
        };
        let body = serde_json::to_string(&view).map_or(Cow::Borrowed("{}"), Cow::Owned);
        let mut out = ToolOutput::succeeded(body);
        out.exit_code = record.exit_code;
        out
    }

    async fn handle_send_input(
        &self,
        process_id: Option<u64>,
        input: Option<String>,
    ) -> ToolOutput {
        let Some(raw) = process_id else {
            return ToolOutput::failed(
                code::INVALID_ARGUMENTS,
                "process_id is required for send_input",
            );
        };
        let Some(input) = input else {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, "input is required for send_input");
        };
        let id = ProcessId::new(raw);
        match self.sessions.is_running(id) {
            None => return not_found(id),
            Some(false) => return already_exited(id, "send input to"),
            Some(true) => {}
        }
        let len = input.len();
        match self.env.write(id, Bytes::from(input)).await {
            Ok(()) => ToolOutput::succeeded(format!("Sent {len} bytes to process {}", id.get())),
            Err(failure) if failure.is_unknown_process() => already_exited(id, "send input to"),
            Err(failure) if failure.is_input_refused() => {
                tracing::debug!(session_id = id.get(), event = EVENT_WRITE_REFUSED);
                ToolOutput::failed(code::SANDBOX_UNAVAILABLE, INPUT_REFUSED)
            }
            Err(failure) => unavailable(&failure),
        }
    }

    async fn handle_kill(&self, process_id: Option<u64>) -> ToolOutput {
        let Some(raw) = process_id else {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, "process_id is required for kill");
        };
        let id = ProcessId::new(raw);
        let Some(exit_done) = self.sessions.mark_kill_requested(id) else {
            return if self.sessions.is_running(id).is_some() {
                already_exited(id, "kill")
            } else {
                not_found(id)
            };
        };
        let asked = self.sessions.kill_asked(id);
        let notified = exit_done.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        match self.env.kill(id).await {
            Ok(()) => {
                asked.accepted();
                if self.sessions.is_running(id) == Some(true)
                    && tokio::time::timeout(self.env.ending_grace(), notified)
                        .await
                        .is_err()
                {
                    self.sessions
                        .force_finish(id, Ending::Signaled(9), ProcessExitKind::Killed);
                }
                ToolOutput::succeeded(format!("Killed process {}", id.get()))
            }
            Err(failure) => {
                if failure.is_unknown_process() {
                    already_exited(id, "kill")
                } else {
                    unavailable(&failure)
                }
            }
        }
    }
}

const fn status_label(record: &ProcessRecord) -> &'static str {
    match record.exit_kind {
        Some(kind) => kind.as_str(),
        None => "running",
    }
}

fn not_found(id: ProcessId) -> ToolOutput {
    ToolOutput::failed(
        code::SESSION_NOT_FOUND,
        &format!("process {} was not found", id.get()),
    )
}

fn already_exited(id: ProcessId, verb: &str) -> ToolOutput {
    ToolOutput::failed(
        code::SESSION_NOT_FOUND,
        &format!(
            "cannot {verb} process {}: process has already exited",
            id.get()
        ),
    )
}
