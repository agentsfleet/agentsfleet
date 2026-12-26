#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::time::Duration;

use af_wire::tool_trace::{
    ARGS_LEAF_MAX_BYTES, ARGS_MAX_BYTES, OUTPUT_EDGE_MAX_BYTES, ToolCallStatus, edge_fits,
};
use serde_json::{Map, json};

use super::{Outcome, Trace, bounded_arguments, encoded_len};
use crate::fixture::{clean, clean_json};

fn ended(output: &str) -> Outcome {
    Outcome::ended(
        ToolCallStatus::Succeeded,
        &clean(output),
        None,
        Duration::from_millis(3),
    )
}

fn numbered(lines: usize) -> String {
    (1..=lines)
        .map(|line| format!("line {line}\n"))
        .collect::<Vec<_>>()
        .concat()
}

#[test]
fn should_keep_a_short_output_whole_in_the_head() {
    let outcome = ended("one\ntwo\n");

    assert_eq!(outcome.head.as_deref(), Some("one\ntwo\n"));
    assert_eq!(outcome.tail, None);
    assert_eq!(outcome.line_count, Some(2));
}

#[test]
fn should_split_a_long_output_into_five_lines_each_end() {
    let outcome = ended(&numbered(12));

    assert_eq!(outcome.head.as_deref(), Some(numbered(5).as_str()));
    let tail = outcome.tail.unwrap();
    assert_eq!(tail, "line 8\nline 9\nline 10\nline 11\nline 12\n");
    assert_eq!(outcome.line_count, Some(12));
}

// Value: a reader of a cut line is told there was more of it; fails_when=the
// cut is silent, splits a character or passes the edge's bound.
#[test]
fn should_mark_one_long_line_cut_on_a_character_boundary() {
    // 1,021 bytes stay beside the mark, which ends inside the 511th "é".
    let outcome = ended(&"é".repeat(OUTPUT_EDGE_MAX_BYTES));

    let (head, tail) = (outcome.head.unwrap(), outcome.tail.unwrap());
    assert_eq!(head, format!("{}…", "é".repeat(510)));
    assert_eq!(tail, format!("…{}", "é".repeat(510)));
    assert!(edge_fits(&head) && edge_fits(&tail));
    assert_eq!(outcome.line_count, Some(1));
}

#[test]
fn should_not_mark_an_edge_that_fits_its_bytes_exactly() {
    let whole = "a".repeat(OUTPUT_EDGE_MAX_BYTES);
    let outcome = ended(&whole);
    assert_eq!(outcome.head.as_deref(), Some(whole.as_str()));
    assert_eq!(outcome.tail, None);

    let over = ended(&format!("{whole}b"));
    let kept = OUTPUT_EDGE_MAX_BYTES - "…".len();
    assert_eq!(over.head, Some(format!("{}…", "a".repeat(kept))));
    assert_eq!(over.tail, Some(format!("…{}b", "a".repeat(kept - 1))));
}

#[test]
fn should_carry_no_edges_for_an_empty_output() {
    let outcome = ended("");

    assert_eq!(
        (outcome.head, outcome.tail, outcome.line_count),
        (None, None, Some(0))
    );
}

#[test]
fn should_carry_an_exit_code_only_when_one_was_given() {
    let ran = Outcome::ended(
        ToolCallStatus::Failed,
        &clean("boom"),
        Some(2),
        Duration::ZERO,
    );

    assert_eq!(ran.exit_code, Some(2));
    assert_eq!(ended("ok").exit_code, None);
    assert_eq!(Outcome::interrupted(Duration::ZERO).line_count, None);
}

#[test]
fn should_cut_each_argument_to_its_leaf_bound() {
    let long = format!("{}é", "a".repeat(ARGS_LEAF_MAX_BYTES - 1));

    let bounded = bounded_arguments(&clean_json(json!({"query": long, "nested": [{long: "y"}]})));

    let cut = format!("{}…", "a".repeat(253));
    assert_eq!(bounded["query"], json!(cut));
    let nested = bounded["nested"][0].as_object().unwrap();
    assert!(
        nested.keys().all(|key| *key == cut),
        "a key is cut like a string"
    );
}

#[test]
fn should_mark_an_argument_cut_before_a_character_the_bound_would_split() {
    let split = format!("{}🌿{}", "a".repeat(251), "a".repeat(9));
    let whole = "é".repeat(ARGS_LEAF_MAX_BYTES / 2);

    let bounded = bounded_arguments(&clean_json(json!({"split": split, "whole": whole})));

    assert_eq!(bounded["split"], json!(format!("{}…", "a".repeat(251))));
    assert_eq!(bounded["whole"], json!(whole), "256 bytes are not cut");
}

#[test]
fn should_empty_arguments_that_stay_too_large_or_are_not_an_object() {
    let wide: Map<String, serde_json::Value> = (0..20)
        .map(|key| (format!("k{key}"), json!("v".repeat(200))))
        .collect();

    assert!(bounded_arguments(&clean_json(serde_json::Value::Object(wide))).is_empty());
    assert!(bounded_arguments(&clean_json(json!(["not", "an", "object"]))).is_empty());
}

#[test]
fn should_keep_arguments_that_encode_to_exactly_their_bound() {
    let mut fields: Map<String, serde_json::Value> = (0..9)
        .map(|key| (format!("a{key}"), json!("x".repeat(200))))
        .collect();
    let room = ARGS_MAX_BYTES - encoded_len(&fields) - r#","z":"""#.len();
    fields.insert("z".to_owned(), json!("x".repeat(room)));
    assert_eq!(encoded_len(&fields), ARGS_MAX_BYTES);

    let kept = bounded_arguments(&clean_json(serde_json::Value::Object(fields.clone())));
    fields.insert("z".to_owned(), json!("x".repeat(room + 1)));
    let emptied = bounded_arguments(&clean_json(serde_json::Value::Object(fields)));

    assert_eq!(kept.len(), 10);
    assert!(emptied.is_empty());
}

/// No count or size caps the trace: 300 calls, each with about 2 KiB of
/// edges, are every one listed with its preview, past the 200 calls and
/// 64 KiB a trace was once held to.
#[test]
fn every_call_is_listed_with_its_preview() {
    let edge = format!("{}\n", "x".repeat(199)).repeat(10);
    let mut trace = Trace::default();
    for number in 1..=300 {
        let arguments = serde_json::from_value(json!({
            "url": format!("https://example.test/jobs/{number}/logs"),
        }))
        .unwrap();
        trace.push(number, "http_request", arguments, ended(&edge));
    }
    let trace = trace.finish();

    assert_eq!(trace.validate(), Ok(()));
    assert_eq!(trace.calls.len(), 300);
    assert!(encoded_len(&trace) > 64 * 1024);
    for (index, call) in trace.calls.iter().enumerate() {
        assert_eq!(call.call_id, (index + 1).to_string());
        assert!(call.output_head.is_some() && call.output_tail.is_some());
    }
}

#[test]
fn should_finish_with_a_known_empty_trace_when_no_tool_ran() {
    assert_eq!(json!(Trace::default().finish()), json!({"calls": []}));
}

#[test]
fn later_calls_and_escaped_citations_count_against_the_remaining_trace_frame() {
    use af_wire::{protocol::MESSAGE_BYTES_MAX, tool_trace::WebSource};
    let mut trace = Trace::default();
    trace.push(1, "web_search", Map::new(), ended("first search"));
    let first_room = trace.source_room();
    let page = WebSource {
        url: "https://docs.test/".into(),
        title: Some("Guide to \"v2\"".into()),
    };
    trace.cite_last(std::slice::from_ref(&page));
    trace.push(2, "http_request", Map::new(), ended("next call"));
    let remaining = trace.source_room();
    assert!(remaining < first_room);
    let saved = trace.finish();
    assert_eq!(saved.calls[0].sources, [page]);
    assert_eq!(remaining + encoded_len(&saved), MESSAGE_BYTES_MAX);
}
