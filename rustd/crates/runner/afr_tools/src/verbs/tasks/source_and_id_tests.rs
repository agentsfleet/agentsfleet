//! Unit tests for missing default `source_turn_id` and deterministic `UUIDv7` operation ids.

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use serde_json::json;

use super::{TaskStart, call_operation_id};
use crate::handler::Typed;
use crate::runtime::ToolErrorCode;
use crate::testing::{RecordingVerbs, call, run_with};

#[tokio::test]
async fn task_start_refuses_when_no_source_turn_id_is_available() {
    let verbs = RecordingVerbs::answering(Ok(String::new()), Ok(true));
    let run = run_with(&verbs);
    let output = call(
        &*Typed::boxed(TaskStart),
        &run,
        json!({
            "title": "Fix lint",
            "objective": "Fix lint errors",
            "target": {"kind": "api_only"},
            "statements": [{
                "id": "lint-green",
                "question": "Does lint pass?",
                "yes": "Lint passes.",
                "no": "Lint fails."
            }]
        }),
    )
    .await;
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::InvalidArguments.into())
    );
    assert!(
        output
            .text
            .contains("No eligible source message or task report turn is available"),
        "{}",
        output.text
    );
    assert_eq!(verbs.asked(), []);
}

#[test]
fn call_operation_id_produces_valid_uuid7_without_turn_prefix_and_spans_variants() {
    let mut variants = BTreeSet::new();
    for call_number in 0..32_u64 {
        let operation_id = call_operation_id("short-turn", "call-1", call_number);
        assert_eq!(
            Uuid7::parse(&operation_id).ok().as_ref().map(Uuid7::as_str),
            Some(operation_id.as_str()),
            "generated operation_id must be valid UUIDv7: {operation_id}"
        );
        if let Some(variant) = operation_id.chars().nth(19) {
            variants.insert(variant);
        }
    }
    assert_eq!(variants, BTreeSet::from(['8', '9', 'a', 'b']));
}
