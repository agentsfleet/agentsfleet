//! What a thread page cuts at.
//!
//! The read decides how many rows a page carries and which row the cursor
//! names before any datastore is reached, so it is proven here;
//! `fleet_messages.rs` is left proving the credential, the two rungs and the
//! ownership layer over HTTP. The write's body is `message_steer/tests.rs`.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test asserts by panicking, and indexes the JSON it built; the manifest's \
              restriction set is for the daemon"
)]

use afd_turns::view::{Cursor, THREAD_DEFAULT_LIMIT, THREAD_MAX_LIMIT, TurnDetailRow};

use super::{page, parse_cursor, requested_limit};

/// When the fixture thread's oldest row was stamped.
const FIRST_AT: jiff::Timestamp = jiff::Timestamp::constant(1_700_000_000, 0);

/// The instant `ordinal` milliseconds after the oldest row.
fn at(ordinal: i64) -> jiff::Timestamp {
    FIRST_AT
        .checked_add(jiff::SignedDuration::from_millis(ordinal))
        .expect("a fixture instant is in range")
}

/// An event id, spelled the way the turn ledger mints one.
fn entry_id(ordinal: i64) -> af_core::id::Uuid7 {
    af_core::id::Uuid7::parse(&format!("0199a0b0-0000-7000-8000-{ordinal:012x}"))
        .expect("a fixture id is a UUIDv7")
}

/// One row whose answer costs `response_bytes` before escaping.
fn row(ordinal: i64, response_bytes: usize) -> TurnDetailRow {
    TurnDetailRow::fixture(&entry_id(ordinal), at(ordinal), "a".repeat(response_bytes))
}

/// A thread of `count` rows, each cheap enough that only the row cap can cut.
fn cheap_thread(count: i64) -> Vec<TurnDetailRow> {
    (0..count).map(|ordinal| row(ordinal, 2)).collect()
}

/// The thread's band when the deployment names none.
fn band() -> af_validate::Ceiling {
    afd_http::paging::Pages::default().thread
}

/// A caller who names no page size gets the served default.
#[test]
fn should_page_at_the_default_when_no_size_is_named() {
    assert_eq!(requested_limit(None, band()).unwrap(), THREAD_DEFAULT_LIMIT);
    // A form field left blank is the same request as no field at all.
    assert_eq!(
        requested_limit(Some(""), band()).unwrap(),
        THREAD_DEFAULT_LIMIT
    );
}

/// `[api]`'s thread page decides both the default and the ceiling, and the
/// refusal names the configured ceiling.
#[test]
fn should_serve_the_configured_thread_band() {
    let configured = af_validate::Ceiling::new(7, 3);
    assert_eq!(requested_limit(None, configured).unwrap(), 3);
    assert_eq!(requested_limit(Some("7"), configured).unwrap(), 7);
    let _refused = requested_limit(Some("8"), configured).unwrap_err();
}

/// Both ends of the served band are accepted.
#[test]
fn should_accept_both_ends_of_the_served_band() {
    assert_eq!(requested_limit(Some("1"), band()).unwrap(), 1);
    assert_eq!(
        requested_limit(Some(&THREAD_MAX_LIMIT.to_string()), band()).unwrap(),
        THREAD_MAX_LIMIT,
    );
}

/// A size outside the band is refused rather than clamped.
///
/// Zero is the one worth naming: clamping it up would answer a page the caller
/// did not ask for, and clamping it down would answer an empty page that reads
/// exactly like a thread with nothing in it.
#[test]
fn should_refuse_a_size_outside_the_band_rather_than_clamp_it() {
    // These are the bytes a caller sends, not a value this daemon holds, so
    // naming them would name nothing.
    // pin test: literal is the contract
    for asked in ["0", "101", "-1", "1000", " 5", "5.0", "five", "0x10"] {
        assert!(
            requested_limit(Some(asked), band()).is_err(),
            "{asked} is not a page size this surface serves"
        );
    }
}

/// The default band is the event store's own thread constants, exactly.
#[test]
fn should_default_to_the_stores_thread_constants() {
    assert_eq!(i64::from(band().max()), THREAD_MAX_LIMIT);
    assert_eq!(i64::from(band().default_rows()), THREAD_DEFAULT_LIMIT);
}

/// A cursor is optional, and one this walk minted comes back whole.
#[test]
fn should_carry_a_cursor_this_walk_minted_back_whole() {
    assert_eq!(parse_cursor(None).unwrap(), None);

    let issued = Cursor::after(FIRST_AT, &entry_id(7));
    let read = parse_cursor(Some(&issued.encode()))
        .unwrap()
        .expect("a cursor this walk minted decodes");
    assert_eq!(read, issued);
}

/// A continuation this walk did not issue is refused.
#[test]
fn should_refuse_a_continuation_this_walk_did_not_issue() {
    for forged in ["not-a-cursor", "!!!!", "MTcwMDAwMDAwMDAwMA"] {
        assert!(
            parse_cursor(Some(forged)).is_err(),
            "{forged} is not a cursor this daemon minted"
        );
    }
}

/// A thread with nothing in it serves nothing.
#[test]
fn should_include_nothing_from_an_empty_thread() {
    assert_eq!(page(&[], THREAD_MAX_LIMIT).items.len(), 0);
}

/// The row cap cuts a page, and only the cap.
#[test]
fn should_cut_a_page_at_the_row_cap() {
    let thread = cheap_thread(3);
    assert_eq!(page(&thread, 2).items.len(), 2);
    assert_eq!(page(&thread, THREAD_MAX_LIMIT).items.len(), 3);
}

/// A page size of zero or less serves nothing.
#[test]
fn should_include_nothing_when_the_cap_admits_nothing() {
    let thread = cheap_thread(3);
    assert_eq!(page(&thread, 0).items.len(), 0);
    assert_eq!(page(&thread, -1).items.len(), 0);
}

/// A page that served everything fetched hands back no continuation.
#[test]
fn should_hand_back_no_continuation_when_the_thread_ended() {
    let thread = cheap_thread(3);
    let served = page(&thread, THREAD_MAX_LIMIT);
    assert_eq!(served.items.len(), 3);
    assert_eq!(served.next_cursor, None);
    assert_eq!(served.total, None);
}

/// The continuation names the LAST ROW SERVED, never the one held back.
///
/// The handler fetches one row more than it serves, so the tail of `fetched` is
/// the row the NEXT page must start at. A cursor minted from it would resume
/// strictly after that row and skip it — a hole in the thread that no client
/// could see, because every page would look complete.
#[test]
fn should_continue_from_the_last_row_served() {
    let thread = cheap_thread(3);
    let served = page(&thread, 2);
    assert_eq!(served.items.len(), 2);

    let handed = served
        .next_cursor
        .expect("a page holding a row back hands back a continuation");
    let resume = Cursor::decode(&handed).expect("the page mints a cursor this walk reads");
    assert_eq!(resume, Cursor::after(at(1), &entry_id(1)));
}

/// A stored trace of `calls` calls, each with a kibibyte at both output edges.
fn heavy_trace(calls: usize) -> String {
    let edge = "a".repeat(1024);
    let calls: Vec<serde_json::Value> = (1..=calls)
        .map(|n| {
            serde_json::json!({"call_id": format!("7:{n}"), "name": "shell",
                "arguments": {"cmd": "make"}, "status": "succeeded",
                "output_head": edge, "output_tail": edge, "duration_ms": 1})
        })
        .collect();
    serde_json::json!({ "calls": calls }).to_string()
}

/// The expanded row serves the stored trace as it was stored, and `null` for
/// a row that recorded none.
#[test]
fn an_expanded_row_serves_its_stored_trace_or_null() {
    let trace = heavy_trace(1);
    let with = row(1, 2).with_tool_calls(trace.clone());
    let served =
        serde_json::to_value(crate::handler::turn::expanded(&with)).expect("a row encodes");
    let stored: serde_json::Value = serde_json::from_str(&trace).expect("the fixture is JSON");
    assert_eq!(served["tool_calls"], stored);

    let without = row(2, 2);
    let served =
        serde_json::to_value(crate::handler::turn::expanded(&without)).expect("a row encodes");
    assert_eq!(
        served.get("tool_calls"),
        Some(&serde_json::Value::Null),
        "not recorded is an explicit null, never an absent key"
    );
    assert!(served.get("uploads").is_none());

    let upload_id = entry_id(9);
    let mut with_uploads = row(3, 2);
    with_uploads.request_json = serde_json::json!({
        "message": "",
        "uploads": [upload_id.to_string()],
    })
    .to_string();
    let mut map = std::collections::BTreeMap::new();
    map.insert(
        upload_id.clone(),
        af_wire::turn::TurnUpload {
            id: upload_id.to_string(),
            name: Some("q3.pdf".to_owned()),
            media_type: "application/pdf".to_owned(),
            size_bytes: 128,
        },
    );
    let rows = [with_uploads];
    let files = super::TurnFiles {
        uploads: map,
        ..super::TurnFiles::default()
    };
    let served = super::page_with_uploads(&rows, 10, &files);
    assert_eq!(served.items[0].uploads.len(), 1);
    assert_eq!(served.items[0].uploads[0].name.as_deref(), Some("q3.pdf"));
}
