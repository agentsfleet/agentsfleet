//! What each frame shape carries, and what the multiplex refuses to emit.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use afd_api_wire::tail::FleetCounters;
use afd_bus::{Message, Subject};

use super::{
    DEFAULT_KIND, Frame, KIND_ACCESS_REVOKED, KIND_ANCHOR, KIND_CATCHING_UP, KIND_HELLO, KIND_KEY,
    kind_of,
};
use crate::error::Error;

/// A fleet identifier, as a channel name hands one back.
const FLEET: &str = "01924f4e-0000-7000-8000-00000000fee7";

/// One publisher's payload, in the shape the runner writes.
const CHUNK: &str = r#"{"kind":"chunk","text":"hi"}"#;

/// `payload` as the hub hands it to every reader of its channel.
fn published(payload: &str) -> Arc<Message> {
    Arc::new(Message {
        subject: Subject::ThreadItems(af_core::id::Uuid7::parse(FLEET).expect("canonical fleet")),
        payload: Arc::new(payload.to_owned()),
    })
}

/// Leading `kind` extraction reads only the anchored leading field and refuses
/// empty, non-leading, malformed, or control-character kinds (falling back to
/// `DEFAULT_KIND` on the activity frame so `axum` never sees a newline).
#[test]
fn kind_extraction_and_control_char_guard() {
    for (payload, expected) in [
        (CHUNK, Some("chunk")),
        (
            r#"{"kind":"turn_received","turn_id":"x"}"#,
            Some("turn_received"),
        ),
        (r#"{"turn_id":"x","kind":"chunk"}"#, None),
        (r#"{"text":"\"kind\":\"fake\""}"#, None),
        (r#"{"kind":""}"#, None),
        ("{}", None),
        ("", None),
        (r#"{"k"#, None),
        ("not json", None),
    ] {
        assert_eq!(kind_of(payload), expected, "{payload}");
    }

    for raw in ["a\nb", "a\rb", "\n", "\r\n", "a\u{0}b", "a\tb"] {
        let payload = format!(r#"{{"kind":"{raw}","text":"hi"}}"#);
        assert_eq!(
            kind_of(&payload),
            None,
            "{raw:?} must not reach the event: line"
        );
        assert_eq!(
            Frame::activity(0, published(&payload)).kind,
            DEFAULT_KIND,
            "the frame still arrives, under the default name"
        );
    }
}

/// Activity frames forward bytes unrewritten; tagged frames splice `fleet_id`
/// first (with JSON escaping), handle empty objects cleanly, and refuse
/// non-object payloads.
#[test]
fn activity_and_tagged_splicing_with_json_escaping() {
    for (seq, payload, expected_kind) in [(7, CHUNK, "chunk"), (1, "{}", DEFAULT_KIND)] {
        let frame = Frame::activity(seq, published(payload));
        assert_eq!(frame.seq, seq);
        assert_eq!(frame.kind, Cow::Borrowed(expected_kind));
        assert_eq!(frame.data, payload);
    }

    let tagged_chunk = format!(r#"{{"fleet_id":"{FLEET}","kind":"chunk","text":"hi"}}"#);
    let tagged_empty = format!(r#"{{"fleet_id":"{FLEET}"}}"#);
    for (seq, payload, expected_kind, expected_data) in [
        (3, CHUNK, "chunk", tagged_chunk),
        (0, "{}", DEFAULT_KIND, tagged_empty),
    ] {
        let frame = Frame::tagged(seq, FLEET, published(payload)).expect("an object takes a tag");
        assert_eq!(frame.seq, seq);
        assert_eq!(frame.kind, Cow::Borrowed(expected_kind));
        assert_eq!(frame.data, expected_data);
    }

    for payload in ["not json", "[", "[]", "", "{", "}", r#""a string""#, "7"] {
        assert_eq!(
            Frame::tagged(0, FLEET, published(payload)),
            Err(Error::Untaggable),
            "{payload} is not an object"
        );
    }

    let escaped =
        Frame::tagged(0, r#"a","evil":"1"#, published("{}")).expect("an object takes a tag");
    let parsed: serde_json::Value =
        serde_json::from_str(&escaped.data.text()).expect("the frame is valid JSON");
    assert_eq!(parsed.get("evil"), None, "the id cannot open a second key");
    assert_eq!(
        parsed.get("fleet_id").and_then(serde_json::Value::as_str),
        Some(r#"a","evil":"1"#)
    );
}

/// Synthetic control frames stay at sequence 0, carry their wire payload (with
/// optional counters on `hello`), and share `KIND_KEY` with `KIND_ANCHOR`.
#[test]
fn synthetic_control_frames_and_kind_anchor() {
    assert_eq!(KIND_ANCHOR, format!("{{\"{KIND_KEY}\":\""));

    let empty = BTreeMap::new();
    for (label, frame, expected_kind, expected_data) in [
        (
            "hello fleet set",
            Frame::hello(&["z1".to_owned(), "z2".to_owned()], &empty),
            KIND_HELLO,
            r#"{"kind":"hello","fleet_ids":["z1","z2"],"counters":{}}"#,
        ),
        (
            "hello empty set",
            Frame::hello(&[], &empty),
            KIND_HELLO,
            r#"{"kind":"hello","fleet_ids":[],"counters":{}}"#,
        ),
        (
            "catching_up",
            Frame::catching_up(3),
            KIND_CATCHING_UP,
            r#"{"kind":"catching_up","dropped":3}"#,
        ),
        (
            "access_revoked",
            Frame::access_revoked(),
            KIND_ACCESS_REVOKED,
            r#"{"kind":"access_revoked","error_code":"UZ-AUTH-001"}"#,
        ),
    ] {
        assert_eq!(frame.seq, 0, "{label}");
        assert_eq!(frame.kind, Cow::Borrowed(expected_kind), "{label}");
        assert_eq!(frame.data, expected_data, "{label}");
    }

    let counters = BTreeMap::from([(
        "z1".to_owned(),
        FleetCounters {
            events_processed: 3,
            budget_used_nanos: 21,
        },
    )]);
    let with_counters = Frame::hello(&["z1".to_owned(), "z2".to_owned()], &counters);
    let parsed: serde_json::Value =
        serde_json::from_str(&with_counters.data.text()).expect("hello is JSON");
    assert_eq!(
        parsed.pointer("/counters/z1/events_processed"),
        Some(&serde_json::json!(3)),
        "the three events that ran before the subscribe are reported before any frame"
    );
    assert_eq!(
        parsed.pointer("/counters/z1/budget_used_nanos"),
        Some(&serde_json::json!("21"))
    );
    assert!(
        parsed.pointer("/counters/z2").is_none(),
        "a fleet the read did not answer for is omitted, never zeroed"
    );
}

/// The frame's half: an activity frame and a wall frame built
/// for three viewers all point at the one payload the hub dispatched, and
/// only the tag's head is the wall frame's own.
#[test]
fn test_frames_share_the_published_payload() {
    let message = published(CHUNK);
    let viewers: Vec<Frame> = (0..3)
        .map(|seq| Frame::activity(seq, Arc::clone(&message)))
        .collect();
    for frame in &viewers {
        let (shared, skip) = frame.data.shared().expect("an activity frame shares");
        assert!(Arc::ptr_eq(shared, &message) && skip == 0);
        assert_eq!(frame.data.tail().as_ptr(), message.payload.as_ptr());
    }

    let wall = Frame::tagged(0, FLEET, Arc::clone(&message)).expect("an object takes a tag");
    assert_eq!(wall.data.head(), format!(r#"{{"fleet_id":"{FLEET}","#));
    assert_eq!(
        wall.data.tail().as_ptr(),
        message.payload[1..].as_ptr(),
        "the publisher's fields are the payload's own bytes, after its brace"
    );
    assert_eq!(
        Arc::strong_count(&message),
        5,
        "the test, three viewers, the wall"
    );
}

/// `Data` text, `Display`, `Debug`, emptiness and equality match the wire line
/// a client sees, regardless of how the underlying bytes are shared.
#[test]
fn data_display_debug_and_equality() {
    let wall = Frame::tagged(0, FLEET, published(CHUNK)).expect("an object takes a tag");
    let expected = format!(r#"{{"fleet_id":"{FLEET}","kind":"chunk","text":"hi"}}"#);
    assert_eq!(wall.data.text(), expected);
    assert_eq!(wall.data.to_string(), expected);
    assert_eq!(format!("{:?}", wall.data), format!("{expected:?}"));
    assert_ne!(wall.data, format!(r#"{{"fleet_id":"{FLEET}""#));
    assert!(!wall.data.is_empty());
    assert!(Frame::activity(0, published("")).data.is_empty());
    assert!(matches!(
        Frame::activity(0, published(CHUNK)).data.text(),
        Cow::Borrowed(_)
    ));

    let one = Frame::activity(0, published(CHUNK));
    let copy = Frame::activity(0, published(CHUNK));
    assert_eq!(one, copy);
    assert_ne!(
        one,
        Frame::activity(0, published(r#"{"kind":"chunk","text":"no"}"#))
    );
    assert_eq!(
        Frame::tagged(0, FLEET, published("{}"))
            .expect("an object takes a tag")
            .data,
        Frame::tagged(0, FLEET, published("{}"))
            .expect("an object takes a tag")
            .data,
    );
}
