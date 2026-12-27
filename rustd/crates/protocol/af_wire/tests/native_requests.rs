//! Native commands retain strict bodies and usage bounds after their HTTP adapters are removed.

use af_wire::protocol::Up;
use garde::Validate as _;
use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;
const RUN: &str = "01924f4e-0000-7000-8000-00000000a11e";

#[test]
fn native_folds_validate_the_nested_cursor_and_run_bound() -> TestResult {
    for (run, cursor, allowed, field) in [
        (RUN, 0, true, ""),
        (RUN, i64::MAX, true, ""),
        (RUN, -1, false, "after_sequence"),
        ("x", 0, false, "run_id"),
    ] {
        let bytes = json!({"type":"folds", "request_id":1, "run_id":run,
            "request":{"fencing_token":7,"after_sequence":cursor}})
        .to_string();
        let command: Up<'_> = serde_json::from_str(&bytes)?;
        if allowed {
            command.validate()?;
        } else {
            let error = command
                .validate()
                .err()
                .ok_or("an invalid native fold was accepted")?;
            assert!(error.to_string().contains(field), "{error}");
        }
    }
    Ok(())
}

#[test]
fn native_report_tool_traces_borrow_the_frame_and_preserve_its_answer() -> TestResult {
    for trace in [json!({"calls":[]}), json!(7), json!({"extra":1})] {
        let bytes = report(&trace).to_string();
        let command: Up<'_> = serde_json::from_str(&bytes)?;
        let Up::Report {
            request_id,
            request,
        } = command
        else {
            return Err("the report discriminator changed".into());
        };
        assert_eq!(request_id.get(), 9);
        assert!(matches!(
            request.response_text,
            std::borrow::Cow::Borrowed("private answer")
        ));
        assert_eq!(
            request.tool_calls.ok_or("the trace was lost")?.byte_len(),
            trace.to_string().len()
        );
        assert_eq!(
            serde_json::to_value(request.as_ref())?.get("tool_calls"),
            Some(&trace)
        );
    }
    Ok(())
}

fn report(trace: &Value) -> Value {
    json!({"type":"report","request_id":9,"request":{
        "run_id":RUN,"turn_id":RUN,"fencing_token":7,"outcome":"processed",
        "failure_reason":null,"failure_detail":"","response_text":"private answer",
        "tokens":0,"requests":[],"telemetry":{"time_to_first_token_ms":0,"wall_ms":1},
        "checkpoint":{"last_turn_id":RUN},"tool_calls":trace
    }})
}

#[test]
fn a_malformed_native_tool_trace_preserves_the_report_and_is_rejected_on_its_own() -> TestResult {
    for trace in [json!(7), json!(["invalid"]), json!({"extra":1})] {
        let bytes = report(&trace).to_string();
        let Up::Report { request, .. } = serde_json::from_str::<Up<'_>>(&bytes)? else {
            return Err("a report became another command".into());
        };
        let failure = request
            .tool_calls
            .ok_or("the trace was lost")?
            .narrow()
            .err()
            .ok_or("an invalid trace was accepted")?;
        assert_eq!(failure, af_wire::tool_trace::TraceRejection::Malformed);
        assert_eq!(request.response_text, "private answer");
    }
    Ok(())
}
