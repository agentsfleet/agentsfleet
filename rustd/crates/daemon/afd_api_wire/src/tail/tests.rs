//! What each frame carries, and the shape the SSE layer reads it through.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use std::borrow::Cow;

use serde_json::{Value, json};

use super::{FleetCounters, TailFrame, TailRow};
use af_wire::turn::TurnSummary;

/// The two columns the channel names and the completion leaves off.
const SCOPE_KEYS: [&str; 2] = ["fleet_id", "workspace_id"];

/// A person's actor, as a steer records it.
const STEER_ACTOR: &str = "steer:user_1";

/// A steer's event type.
const CHAT: &str = "chat";

fn row() -> TurnSummary<'static> {
    TurnSummary {
        fleet_id: Cow::Borrowed("fleet-1"),
        turn_id: Cow::Borrowed("1725000000000-0"),
        workspace_id: Cow::Borrowed("ws-1"),
        actor: Cow::Borrowed(STEER_ACTOR),
        event_type: Cow::Borrowed(CHAT),
        status: Cow::Borrowed("processed"),
        tokens: Some(1200),
        wall_ms: Some(12_000),
        failure_label: None,
        failure_detail: None,
        effort_fallback: None,
        resumes_turn_id: None,
        created_at: jiff::Timestamp::constant(1_725_000_000, 0),
        updated_at: jiff::Timestamp::constant(1_725_000_012, 0),
        cost_nanos: Some(40_000_000),
        durable_task_id: None,
        durable_task_title: None,
    }
}

/// Where the fleet's counters stand, as a frame carries them.
const COUNTERS: FleetCounters = FleetCounters {
    events_processed: 7,
    budget_used_nanos: 40_000_000,
};

fn rendered(frame: &TailFrame<'_>) -> (String, Value) {
    let text = serde_json::to_string(frame).expect("every tail frame serializes");
    let value = serde_json::from_str(&text).expect("and is JSON");
    (text, value)
}

/// The completion is the events-list row plus the two fleet facts, and
/// nothing the row carries is renamed or dropped on the way but the two
/// scope columns — the client folds it with the same decoder it uses for
/// a backfilled page, and the workspace multiplex adds the scope back as
/// its one leading `fleet_id`.
#[test]
fn should_carry_the_whole_terminal_row_on_a_completion() {
    let (text, value) = rendered(&TailFrame::TurnComplete {
        event: Box::new(TailRow::from(row())),
        final_reply: Some(Cow::Borrowed("Done.")),
        continued_by_turn_id: Some(Cow::Borrowed("01910000-0000-7000-8000-000000000099")),
        fleet_status: Cow::Borrowed("archived"),
        pending_approvals: 2,
        counters: Some(COUNTERS),
    });
    assert_eq!(
        value["continued_by_turn_id"],
        json!("01910000-0000-7000-8000-000000000099")
    );
    let row_value = serde_json::to_value(row()).expect("the row serializes");
    for (key, expected) in row_value.as_object().expect("a row is an object") {
        if SCOPE_KEYS.contains(&key.as_str()) {
            assert!(
                value.get(key).is_none(),
                "{key} is the channel's to name, not the frame's: {text}"
            );
            continue;
        }
        assert_eq!(&value[key], expected, "{key} rides the frame unchanged");
    }
    assert_eq!(value["fleet_status"], json!("archived"));
    assert_eq!(value["pending_approvals"], json!(2));
    assert_eq!(value["cost_nanos"], json!("40000000"));
    assert_eq!(value["final_reply"], json!("Done."));
}
