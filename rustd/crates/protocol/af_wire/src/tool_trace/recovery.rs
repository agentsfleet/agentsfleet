//! Deterministic backend classification of recovered tool failures within a
//! run's trace so every consumer (web app, CLI, API) agrees on whether a failed
//! step was superseded by later success.

use serde_json::{Map, Value};

use super::{ToolCallStatus, ToolTraceCall};

const COMMAND_JOB: &str = "command";
const READ_METHOD: &str = "GET";

/// Marks each failed call in `calls` as `recovered = true` when the run ended
/// on a succeeding call and a later succeeding call made the failed step good.
pub fn classify_recovered(mut calls: &mut [ToolTraceCall<'_>]) {
    if !calls
        .last()
        .is_some_and(|last| last.status == ToolCallStatus::Succeeded)
    {
        return;
    }
    while let Some((call, rest)) = calls.split_first_mut() {
        if call.status == ToolCallStatus::Failed {
            call.recovered = rest
                .iter()
                .any(|later| later.status == ToolCallStatus::Succeeded && makes_good(call, later));
        }
        calls = rest;
    }
}

fn is_lookup(name: &str) -> bool {
    matches!(name, "file_read" | "ls" | "find" | "grep")
}

fn makes_good(failed: &ToolTraceCall<'_>, later: &ToolTraceCall<'_>) -> bool {
    is_lookup(&failed.name) || job_key(failed) == job_key(later)
}

fn job_key(call: &ToolTraceCall<'_>) -> String {
    match call.name.as_ref() {
        "run_command" | "shell" => COMMAND_JOB.to_owned(),
        "file_write" | "file_edit" => format!("write {}", path_arg(&call.arguments)),
        "http_request" => {
            let method = string_arg(&call.arguments, "method").unwrap_or(READ_METHOD);
            if method == READ_METHOD {
                method.to_owned()
            } else {
                format!(
                    "{method} {}",
                    string_arg(&call.arguments, "url").unwrap_or("")
                )
            }
        }
        "manage_process" => format!(
            "manage_process {}",
            scalar_arg(&call.arguments, "process_id")
                .or_else(|| scalar_arg(&call.arguments, "session_id"))
                .unwrap_or_default()
        ),
        "git" => format!("git {}", first_array_arg(&call.arguments, "args")),
        "trigger_add" => format!(
            "trigger_add {}",
            string_arg(&call.arguments, "kind").unwrap_or("")
        ),
        "request_access" => format!(
            "request_access {}",
            string_arg(&call.arguments, "name").unwrap_or("")
        ),
        "schedule" | "browser" => format!(
            "{} {}",
            call.name,
            string_arg(&call.arguments, "action").unwrap_or("")
        ),
        other => other.to_owned(),
    }
}

fn string_arg<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn path_arg(args: &Map<String, Value>) -> &str {
    string_arg(args, "path")
        .or_else(|| string_arg(args, "file_path"))
        .unwrap_or("")
}

fn scalar_arg(args: &Map<String, Value>, key: &str) -> Option<String> {
    match args.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn first_array_arg(args: &Map<String, Value>, key: &str) -> String {
    args.get(key)
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .map_or_default(|val| val.as_str().map_or_else(|| val.to_string(), str::to_owned))
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use serde_json::{Map, Value, json};

    use super::{ToolCallStatus, ToolTraceCall, classify_recovered};

    fn make(
        id: &str,
        name: &'static str,
        args: &Value,
        status: ToolCallStatus,
    ) -> ToolTraceCall<'static> {
        let arguments = args.as_object().cloned().unwrap_or_else(Map::new);
        ToolTraceCall {
            call_id: Cow::Owned(id.to_owned()),
            name: Cow::Borrowed(name),
            arguments,
            status,
            recovered: false,
            output_head: None,
            output_tail: None,
            output_line_count: None,
            exit_code: None,
            duration_ms: 1,
            changes: Vec::new(),
            sources: Vec::new(),
        }
    }

    #[test]
    fn failed_lookup_and_retried_file_or_http_jobs_mark_recovered() {
        let mut calls = vec![
            make(
                "1",
                "file_read",
                &json!({"path": "missing.txt"}),
                ToolCallStatus::Failed,
            ),
            make(
                "2",
                "run_command",
                &json!({"command_line": "false"}),
                ToolCallStatus::Failed,
            ),
            make(
                "3",
                "file_write",
                &json!({"path": "a.rs"}),
                ToolCallStatus::Failed,
            ),
            make(
                "4",
                "http_request",
                &json!({"method": "POST", "url": "https://a.test"}),
                ToolCallStatus::Failed,
            ),
            make(
                "5",
                "http_request",
                &json!({"method": "GET", "url": "https://a.test"}),
                ToolCallStatus::Failed,
            ),
            make(
                "6",
                "shell",
                &json!({"command_line": "true"}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "7",
                "file_edit",
                &json!({"file_path": "a.rs"}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "8",
                "http_request",
                &json!({"method": "POST", "url": "https://a.test"}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "9",
                "http_request",
                &json!({"url": "https://b.test"}),
                ToolCallStatus::Succeeded,
            ),
        ];
        classify_recovered(&mut calls);
        assert!(calls.iter().take(5).all(|c| c.recovered));
        assert!(calls.iter().skip(5).all(|c| !c.recovered));
    }

    #[test]
    fn retried_process_git_trigger_access_schedule_and_custom_jobs_mark_recovered() {
        let mut calls = vec![
            make(
                "1",
                "manage_process",
                &json!({"process_id": 7}),
                ToolCallStatus::Failed,
            ),
            make(
                "2",
                "git",
                &json!({"args": ["push"]}),
                ToolCallStatus::Failed,
            ),
            make(
                "3",
                "trigger_add",
                &json!({"kind": "webhook"}),
                ToolCallStatus::Failed,
            ),
            make(
                "4",
                "request_access",
                &json!({"name": "github"}),
                ToolCallStatus::Failed,
            ),
            make(
                "5",
                "schedule",
                &json!({"action": "create"}),
                ToolCallStatus::Failed,
            ),
            make("6", "custom_tool", &json!({}), ToolCallStatus::Failed),
            make(
                "7",
                "manage_process",
                &json!({"session_id": "7"}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "8",
                "git",
                &json!({"args": ["push", "--set-upstream"]}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "9",
                "trigger_add",
                &json!({"kind": "webhook"}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "10",
                "request_access",
                &json!({"name": "github"}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "11",
                "schedule",
                &json!({"action": "create"}),
                ToolCallStatus::Succeeded,
            ),
            make("12", "custom_tool", &json!({}), ToolCallStatus::Succeeded),
        ];
        classify_recovered(&mut calls);
        assert!(calls.iter().take(6).all(|c| c.recovered));
        assert!(calls.iter().skip(6).all(|c| !c.recovered));
    }

    #[test]
    fn different_jobs_or_ending_on_failure_do_not_recover() {
        let mut mismatch = vec![
            make(
                "1",
                "file_write",
                &json!({"path": "a.rs"}),
                ToolCallStatus::Failed,
            ),
            make(
                "2",
                "file_write",
                &json!({"path": "b.rs"}),
                ToolCallStatus::Succeeded,
            ),
            make(
                "3",
                "manage_process",
                &json!({"process_id": true}),
                ToolCallStatus::Failed,
            ),
            make("4", "git", &json!({"args": [1]}), ToolCallStatus::Failed),
            make(
                "5",
                "browser",
                &json!({"action": "open"}),
                ToolCallStatus::Succeeded,
            ),
        ];
        classify_recovered(&mut mismatch);
        assert!(mismatch.iter().all(|c| !c.recovered));

        let mut ended_failed = vec![
            make(
                "1",
                "file_read",
                &json!({"path": "a"}),
                ToolCallStatus::Failed,
            ),
            make("2", "run_command", &json!({}), ToolCallStatus::Succeeded),
            make("3", "run_command", &json!({}), ToolCallStatus::Failed),
        ];
        classify_recovered(&mut ended_failed);
        assert!(ended_failed.iter().all(|c| !c.recovered));
    }
}
