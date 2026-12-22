#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "a test asserts by panicking, and indexes the JSON it built"
)]

use std::sync::LazyLock;

use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_wire::tool_trace::RawToolTrace;
use serde_json::{Value, json};

use super::{EVENT_TRACE_DROPPED, TraceOwner, stored};

/// The fence the fixture run holds.
const FENCE: i64 = 7;

/// The fleet that ran the fixture run.
static FLEET: LazyLock<Uuid7> = LazyLock::new(|| {
    Uuid7::parse("01924f4e-0000-7000-8000-00000000fee7").expect("fixture fleet id")
});

/// The event the fixture run answered.
static EVENT: LazyLock<Uuid7> = LazyLock::new(|| {
    Uuid7::parse("01924f4e-0000-7000-8000-0000000000e9").expect("fixture event id")
});

/// The owner every stored trace here is scoped to.
fn owner() -> TraceOwner<'static> {
    TraceOwner {
        fleet_id: &FLEET,
        turn_id: &EVENT,
        fence: FENCE,
    }
}

/// One call the way a runner sends it, numbered `n`.
fn call(n: usize) -> Value {
    json!({"call_id": n.to_string(), "name": "file_read", "arguments": {"path": "README.md"},
           "status": "succeeded", "output_head": "# agentsfleet", "output_line_count": 214,
           "duration_ms": 12})
}

/// What the event row would store for `sent`.
fn stored_from(sent: &str) -> Option<Value> {
    let raw: RawToolTrace<'_> = serde_json::from_str(sent).expect("any JSON is carried");
    stored(Some(raw), owner()).map(|text| serde_json::from_str(&text).expect("stored JSON"))
}

#[test]
fn a_stored_trace_carries_fenced_call_ids_and_nothing_else_changes() {
    let sent = json!({"calls": [call(1), call(2)]});
    let kept = stored_from(&sent.to_string()).expect("a valid trace is kept");
    assert_eq!(kept["calls"][0]["call_id"], json!("7:1"));
    assert_eq!(kept["calls"][1]["call_id"], json!("7:2"));
    let mut unfenced = kept;
    for (n, call) in unfenced["calls"]
        .as_array_mut()
        .expect("calls")
        .iter_mut()
        .enumerate()
    {
        call["call_id"] = json!((n + 1).to_string());
    }
    assert_eq!(unfenced, sent, "only the call ids are rewritten");
}

#[test]
fn no_trace_sent_stores_none_and_logs_nothing() {
    let log = Capture::install();
    assert_eq!(stored(None, owner()), None);
    assert!(log.events().is_empty(), "{:?}", log.events());
}

/// No count caps a trace: 300 calls, past the 200 it was once held to, are
/// every one stored.
#[test]
fn a_trace_of_300_calls_is_stored_whole() {
    let calls: Vec<Value> = (1..=300).map(call).collect();
    let sent = json!({ "calls": calls }).to_string();
    let kept = stored_from(&sent).expect("no count caps a trace");
    assert_eq!(kept["calls"].as_array().map(Vec::len), Some(300));
    assert_eq!(kept["calls"][299]["call_id"], json!("7:300"));
}

#[test]
fn a_trace_over_a_bound_is_dropped_with_a_log_line_carrying_no_content() {
    let log = Capture::install();
    let mut over = call(2);
    over["output_head"] = json!("1\n2\n3\n4\n5\n6");
    let sent = json!({"calls": [call(1), over]}).to_string();
    assert_eq!(stored_from(&sent), None);
    let line = log.only(EVENT_TRACE_DROPPED);
    assert_eq!(line.level, tracing::Level::WARN);
    assert_eq!(line.field("reason"), Some("edge_too_large"));
    assert_eq!(
        line.field("fleet_id"),
        Some(Uuid7::as_str(owner().fleet_id))
    );
    assert_eq!(
        line.field("agentsfleet_turn_id"),
        Some(Uuid7::as_str(owner().turn_id))
    );
    assert_eq!(line.field("bytes"), Some(sent.len().to_string().as_str()));
    assert!(
        line.fields.values().all(|value| !value.contains("README")),
        "the trace body is never logged: {:?}",
        line.fields
    );
}

#[test]
fn a_trace_of_the_wrong_shape_is_dropped_as_malformed() {
    let log = Capture::install();
    assert_eq!(stored_from("7"), None);
    assert_eq!(
        log.only(EVENT_TRACE_DROPPED).field("reason"),
        Some("malformed")
    );
}

#[test]
fn stored_trace_marks_recovered_failures_without_touching_unrecovered_calls() {
    let mut failed_read = call(1);
    failed_read["status"] = json!("failed");
    let mut failed_shell = call(2);
    failed_shell["name"] = json!("shell");
    failed_shell["status"] = json!("failed");
    let sent = json!({"calls": [failed_read, failed_shell, call(3)]}).to_string();
    let kept = stored_from(&sent).expect("valid trace");
    assert_eq!(kept["calls"][0]["recovered"], json!(true));
    assert!(
        kept["calls"][1].get("recovered").is_none(),
        "unrecovered shell call omits recovered"
    );
    assert!(
        kept["calls"][2].get("recovered").is_none(),
        "succeeded call omits recovered"
    );
}
