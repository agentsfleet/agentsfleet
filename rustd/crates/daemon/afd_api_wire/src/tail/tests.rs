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

/// The anchor the SSE layer reads the frame's name from.
const KIND_ANCHOR: &str = "{\"kind\":\"";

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

/// A steer's turn, as the route publishes it.
fn admitted() -> TailFrame<'static> {
    TailFrame::TurnAdmitted {
        turn_id: Cow::Borrowed("1725000000000-3"),
        actor: Cow::Borrowed(STEER_ACTOR),
        event_type: Cow::Borrowed(CHAT),
        message: Cow::Borrowed("check the tests"),
        message_trimmed: false,
        created_at: jiff::Timestamp::constant(1_725_000_000, 0),
    }
}

/// Every frame leads with `kind`, flattens its counter snapshot onto the root
/// object (except `turn_admitted`, which carries the typed message and no
/// counters), and omits `final_reply` when absent.
#[test]
fn every_frame_leads_with_its_kind_and_flattens_counters() {
    let cases = [
        ("turn_admitted", admitted(), false),
        (
            "turn_received",
            TailFrame::TurnReceived {
                turn_id: Cow::Borrowed("e"),
                actor: Cow::Borrowed("cron"),
                event_type: Cow::Borrowed("cron"),
                created_at: jiff::Timestamp::constant(1, 0),
                message: None,
                message_trimmed: false,
                counters: Some(COUNTERS),
            },
            true,
        ),
        (
            "turn_complete",
            TailFrame::TurnComplete {
                event: Box::new(TailRow::from(row())),
                final_reply: None,
                continued_by_turn_id: None,
                fleet_status: Cow::Borrowed("active"),
                pending_approvals: 0,
                counters: Some(COUNTERS),
            },
            true,
        ),
        (
            "gate_opened",
            TailFrame::GateOpened {
                gate_id: Cow::Borrowed("g"),
                turn_id: Cow::Borrowed("e"),
                pending_approvals: 1,
                counters: Some(COUNTERS),
            },
            true,
        ),
        (
            "gate_resolved",
            TailFrame::GateResolved {
                gate_id: Cow::Borrowed("g"),
                turn_id: Some(Cow::Borrowed("e")),
                status: Cow::Borrowed("approved"),
                resolved_by: Cow::Borrowed("human:x"),
                pending_approvals: 0,
                counters: Some(COUNTERS),
            },
            true,
        ),
    ];

    for (kind, frame, has_counters) in cases {
        let (text, value) = rendered(&frame);
        let object = value.as_object().expect("a frame is an object");
        assert!(
            text.starts_with(&format!("{KIND_ANCHOR}{kind}\"")),
            "{kind} must lead its payload: {text}"
        );
        assert_eq!(value["kind"], json!(kind));
        if has_counters {
            assert!(
                object.contains_key("events_processed") && object.contains_key("budget_used_nanos"),
                "the counters must be the frame's own keys: {text}"
            );
            assert!(
                object.get("counters").is_none(),
                "the snapshot is flat, not nested under its field name: {text}"
            );
            assert_eq!(
                value["events_processed"],
                json!(7),
                "{kind} dropped its event count: {text}"
            );
            assert_eq!(
                value["budget_used_nanos"],
                json!("40000000"),
                "{kind} dropped its spend: {text}"
            );
        } else {
            assert_eq!(value["turn_id"], json!("1725000000000-3"), "{text}");
            assert_eq!(value["actor"], json!(STEER_ACTOR), "{text}");
            assert_eq!(value["message"], json!("check the tests"), "{text}");
            assert_eq!(value["created_at"], json!("2024-08-30T06:40:00Z"), "{text}");
            assert!(object.get("events_processed").is_none(), "{text}");
        }
        if kind == "turn_complete" {
            assert!(
                object.get("final_reply").is_none(),
                "absent replies use detail fallback"
            );
            assert!(
                object.get("continued_by_turn_id").is_none(),
                "absent continuation omits the key"
            );
        }
    }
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

/// Optional fields follow explicit presence rules: a runless gate spells
/// `turn_id` as `null`, unread counters are omitted rather than zeroed, and
/// `turn_received` carries `message` only when supplied.
#[test]
fn optional_fields_follow_absent_and_null_rules() {
    let (resolved_text, resolved) = rendered(&TailFrame::GateResolved {
        gate_id: Cow::Borrowed("g"),
        turn_id: None,
        status: Cow::Borrowed("timed_out"),
        resolved_by: Cow::Borrowed("sweeper"),
        pending_approvals: 0,
        counters: None,
    });
    assert_eq!(resolved["turn_id"], Value::Null, "{resolved_text}");
    assert!(
        resolved.get("events_processed").is_none() && resolved.get("budget_used_nanos").is_none(),
        "unread counters must be absent, not zero: {resolved_text}"
    );

    let received = |message: Option<&'static str>| TailFrame::TurnReceived {
        turn_id: Cow::Borrowed("e"),
        actor: Cow::Borrowed(STEER_ACTOR),
        event_type: Cow::Borrowed(CHAT),
        created_at: jiff::Timestamp::constant(1, 0),
        message: message.map(Cow::Borrowed),
        message_trimmed: false,
        counters: None,
    };

    for (message, expected_message) in [(Some("hi"), Some(json!("hi"))), (None, None)] {
        let (text, value) = rendered(&received(message));
        let object = value.as_object().expect("a frame is an object");
        assert_eq!(value["kind"], json!("turn_received"), "{text}");
        assert_eq!(object.get("message"), expected_message.as_ref(), "{text}");
        assert!(
            object.get("events_processed").is_none(),
            "an unread counter must be absent, not zero: {text}"
        );
        assert!(
            object.get("budget_used_nanos").is_none(),
            "an unread counter must be absent, not zero: {text}"
        );
    }
}
