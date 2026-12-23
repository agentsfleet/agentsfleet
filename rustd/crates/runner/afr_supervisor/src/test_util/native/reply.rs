//! Healthy native replies share the same wire fixtures as scripted unit peers.

use af_wire::protocol::Up;
use serde_json::{Value, json};

use crate::{
    client::Verb,
    test_util::{Healthy, RUNNER_ID},
};

pub(super) fn answer(healthy: &Healthy, message: &Up<'_>) -> Option<Value> {
    let response = match message {
        Up::Hello { request_id, .. } => json!({"type":"prepared", "request_id":request_id,
            "connection_id":RUNNER_ID, "previous_connection_id":null}),
        Up::Confirm {
            request_id,
            connection_id,
        } => json!({"type":"welcome", "request_id":request_id,
            "connection_id":connection_id, "heartbeat_interval_ms":healthy.interval_ms,
            "heartbeat_expires_at":healthy.granted_until.to_string()}),
        Up::Heartbeat { request_id, .. } => {
            json!({"type":"heartbeat_ack", "request_id":request_id,
            "answer":{"status":"ok", "response":{
                "heartbeat_expires_at":healthy.granted_until.to_string(),
                "cancel_attempts":[],
                "policy":healthy.to(Some(Verb::Heartbeat)),
            }}})
        }
        Up::UsageReport {
            request_id,
            attempt_id,
            seq,
            ..
        } => json!({"type":"usage_ack", "request_id":request_id, "attempt_id":attempt_id,
            "answer":{"status":"ok", "response":{"recorded_through":seq}}}),
        Up::Ping { request_id } => json!({"type":"pong", "request_id":request_id}),
        Up::Report {
            request_id,
            request,
        } => json!({"type":"report_ack", "request_id":request_id,
        "run_id":request.run_id, "answer":{"status":"ok", "response":af_wire::report::ReportResponse {
            ok: true, park: request.parked_until.map(|expires_at| af_wire::report::AcceptedPark {
                run_id: request.run_id.to_string(), fencing_token: request.fencing_token, expires_at,
            }),
        }}}),
        Up::Folds {
            request_id, run_id, ..
        } => json!({"type":"folded", "request_id":request_id,
            "run_id":run_id, "answer":ok(healthy, Verb::Folds)}),
        Up::Ready { .. } | Up::Progress { .. } => return None,
        Up::TurnCheckpoint {
            request_id,
            run_id,
            request,
        } => json!({"type":"turn_checkpoint", "request_id":request_id,
            "run_id":run_id, "operation_id":request.operation_id, "kind":request.action.kind(),
            "answer":{"status":"refused","error_code":af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE.as_str(),
            "detail":"This scripted peer has no durable checkpoint store.","retryable":false}}),
        // A fresh fleet chat reads its thread's saved summary at its start.
        Up::ContextLoad {
            request_id, run_id, ..
        } => json!({"type":"context_loaded", "request_id":request_id,
            "run_id":run_id, "answer":ok(healthy, Verb::ContextLoad)}),
        // A save moves the stored row one generation past the one it names.
        Up::ContextSave {
            request_id,
            run_id,
            request,
        } => json!({"type":"context_saved", "request_id":request_id, "run_id":run_id,
        "answer":{"status":"ok", "response":af_wire::context::ContextSaveResponse {
            resource_version: request.resource_version.saturating_add(1),
        }}}),
    };
    Some(response)
}

fn ok(healthy: &Healthy, verb: Verb) -> Value {
    json!({"status":"ok", "response":healthy.to(Some(verb))})
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::num::NonZeroU64;

    use af_wire::context::ContextSaveRequest;
    use af_wire::protocol::Up;
    use af_wire::runner::{AssignedPolicy, NetworkPolicy, SandboxTier};
    use serde_json::json;

    use super::answer;
    use crate::test_util::Healthy;

    #[test]
    fn answer_handles_parked_report_and_context_save() {
        let healthy = Healthy {
            assigned: AssignedPolicy {
                durable_tasks_enabled: false,
                decision_model_id: None,
                sandbox_tier: SandboxTier::Firecracker,
                network_policy: NetworkPolicy::AllowAll,
                registry_allowlist: Vec::new(),
                worker_count: 1,
            },
            interval_ms: 1000,
            granted_until: af_core::clock::now(),
        };
        let req_id = NonZeroU64::new(1).unwrap_or_else(|| unreachable!());
        let report = Up::Report {
            request_id: req_id,
            request: Box::new(Cow::Owned(af_wire::report::ReportRequest {
                artifacts: Vec::new(),
                run_id: Cow::Borrowed("run-1"),
                turn_id: Cow::Borrowed("turn-1"),
                fencing_token: 1,
                outcome: af_wire::report::Outcome::Processed,
                durable_task: None,
                failure_reason: None,
                failure_detail: Cow::Borrowed(""),
                response_text: Cow::Borrowed("ok"),
                tokens: 0,
                requests: af_wire::usage::RequestLines::default(),
                telemetry: af_wire::report::ReportTelemetry {
                    time_to_first_token_ms: 0,
                    wall_ms: 1,
                    segments: None,
                },
                checkpoint: af_wire::report::ReportCheckpoint {
                    last_turn_id: Cow::Borrowed("turn-1"),
                },
                tool_calls: None,
                parked_until: Some(af_core::clock::now()),
                folded_through_sequence: None,
                memory: Vec::new(),
                share_overlay: None,
            })),
        };
        assert!(answer(&healthy, &report).is_some());

        let save = Up::ContextSave {
            request_id: req_id,
            run_id: Cow::Borrowed("run-1"),
            request: Cow::Owned(ContextSaveRequest {
                fencing_token: 1,
                resource_version: 2,
                checkpoint: json!({}),
            }),
        };
        let saved = answer(&healthy, &save);
        assert_eq!(
            saved
                .as_ref()
                .and_then(|v| v.pointer("/answer/response/resource_version"))
                .and_then(serde_json::Value::as_u64),
            Some(3)
        );
    }
}
