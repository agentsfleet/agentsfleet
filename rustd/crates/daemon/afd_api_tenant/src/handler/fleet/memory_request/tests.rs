//! Everything a memory URL can be, and what each of them earns.
//!
//! The whole refusal surface in front of `memory.entries` is decided by
//! [`super::Read::parse`] and [`super::memory_key`], both of them total and
//! datastore-free — so it is proven here rather than by driving HTTP, and the
//! HTTP suite is left proving the guard, the rungs and the ownership layer.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use af_core::id::Uuid7;
use af_core::paging::Cursor;
use af_wire::memory::INDEXED_TEXT_MAX_BYTES;
use afd_memory::page::View;

use af_core::paging::CEILING;

use super::{Read, form_decode, memory_key, row_id};

/// The fleet that wrote a cursor's boundary row.
const WRITER: &str = "01990000-0000-7000-8000-0000000000d1";

/// A path under the memories item template, as the router hands it over.
fn item(key: &str) -> String {
    format!("/v1/workspaces/w/fleets/f/memories/{key}")
}

/// Query parsing settles view precedence, default and explicit limits,
/// first-occurrence wins, unknown parameters, and invalid limit refusals.
#[test]
fn query_view_limit_and_defaults() {
    let default = i64::from(CEILING.default_rows());

    for (query, expected_view, expected_limit) in [
        ("", View::Recent, default),
        ("query=", View::Recent, default),
        ("category=", View::Recent, default),
        ("query=&category=", View::Recent, default),
        ("limit=", View::Recent, default),
        ("starting_after=", View::Recent, default),
        ("query=monday", View::Search("monday"), default),
        ("query=x", View::Search("x"), default),
        ("category=core", View::Category("core"), default),
        // Both named: search wins and category is ignored, never intersected.
        (
            "query=monday&category=core",
            View::Search("monday"),
            default,
        ),
        ("limit=25", View::Recent, 25),
        ("limit=1", View::Recent, 1),
        // Repeated parameter keeps its first occurrence.
        ("limit=1&limit=2", View::Recent, 1),
        ("query=first&query=second", View::Search("first"), default),
        // Unread parameters are ignored rather than refused.
        ("sort=name&page=2&limit=5", View::Recent, 5),
    ] {
        let read = Read::parse(query, CEILING).expect("valid query parses");
        assert_eq!(read.view(), expected_view, "{query}");
        assert_eq!(read.limit, expected_limit, "{query}");
        assert_eq!(read.after, None, "{query}");
    }

    // Non-positive, non-integer, overflowing, or doubly-wrong limits are refused.
    for query in [
        "limit=0",
        "limit=-5",
        "limit=abc",
        "limit=1.5",
        "limit=99999999999999999999",
        "limit=0&starting_after=not-a-cursor",
    ] {
        assert!(
            Read::parse(query, CEILING).is_err(),
            "{query} is not a page size"
        );
    }
}

/// Cursors issued by this walk round-trip with writer and colon-bearing keys
/// intact; foreign or malformed continuation tokens are refused.
#[test]
fn cursor_round_trip_and_refusals() {
    let writer = Uuid7::parse(WRITER).unwrap();
    let instant = jiff::Timestamp::constant(1_700_000_000, 0);
    let issued = Cursor::Timestamp {
        at: instant,
        id: row_id(&writer, "deploy:target"),
    };

    for (query, expected_key) in [
        (
            format!("starting_after=2023-11-14T22:13:20Z:{WRITER}:goal:current"),
            "goal:current",
        ),
        (format!("starting_after={issued}"), "deploy:target"),
    ] {
        let read = Read::parse(&query, CEILING).expect("a timestamp cursor is this walk's own");
        let after = read.after.expect("the boundary was parsed");
        assert_eq!(after.created_at, instant, "{query}");
        assert_eq!(after.fleet, writer, "{query}");
        assert_eq!(after.key, expected_key, "{query}");
    }

    let no_key = format!("2023-11-14T22:13:20Z:{WRITER}:");
    for token in [
        "not-a-cursor",
        "abc:key",
        "2023-11-14T22:13:20Z:",
        // The row half names no writer, so it names no one row.
        "2023-11-14T22:13:20Z:goal:current",
        "2023-11-14T22:13:20Z:goal",
        no_key.as_str(),
        // A text-boundary cursor names a sort this walk does not have.
        "s:cHJvZA:019abc",
    ] {
        let query = format!("starting_after={token}");
        assert!(
            Read::parse(&query, CEILING).is_err(),
            "{token} is not this walk's cursor"
        );
    }
}

/// Query strings form-decode `%XX` and `+` (keeping `%2B` as `+`) and refuse
/// malformed escapes or embedded NUL bytes anywhere in the query string.
#[test]
fn form_decoding_and_malformed_escapes() {
    for (query, expected) in [
        ("query=hello%20world", "hello world"),
        ("query=hello+world", "hello world"),
        // An encoded plus stays a plus: substitution runs before escape decoding.
        ("query=a%2Bb", "a+b"),
    ] {
        assert_eq!(
            Read::parse(query, CEILING).unwrap().view(),
            View::Search(expected),
            "{query}"
        );
    }
    assert_eq!(form_decode("plain").as_deref(), Some("plain"));

    for query in [
        "query=100%",
        "query=a%2",
        "query=a%zz",
        "limit=10&junk=%2",
        "query=foo%00bar",
    ] {
        assert!(
            Read::parse(query, CEILING).is_err(),
            "{query} must be refused"
        );
    }
}

/// Path memory keys percent-decode without turning `+` into a space, enforce
/// the decoded byte ceiling, and refuse empty, non-UTF-8, NUL or malformed keys.
#[test]
fn memory_key_decoding_and_bounds() {
    for (raw, expected) in [
        ("wrong-lesson", "wrong-lesson"),
        ("style%2Fkey", "style/key"),
        ("path%20space", "path space"),
        // A raw plus in a path is literal, unlike form-decoded query strings.
        ("path+plus", "path+plus"),
        ("100%25", "100%"),
    ] {
        assert_eq!(memory_key(&item(raw)).unwrap(), expected, "{raw}");
    }

    // The bound is on decoded bytes, whether raw or percent-encoded.
    let at_cap = "k".repeat(INDEXED_TEXT_MAX_BYTES);
    let encoded_cap = "%41".repeat(INDEXED_TEXT_MAX_BYTES);
    for raw in [&at_cap, &encoded_cap] {
        assert_eq!(
            memory_key(&item(raw)).unwrap().len(),
            INDEXED_TEXT_MAX_BYTES
        );
    }

    let over = "k".repeat(INDEXED_TEXT_MAX_BYTES + 1);
    let encoded_over = "%41".repeat(INDEXED_TEXT_MAX_BYTES + 1);
    for raw in [
        "",
        "bad%2",
        "bad%",
        "bad%zz",
        "%",
        "%+a",
        "%-a",
        "%FF%FE",
        "foo%00bar",
        over.as_str(),
        encoded_over.as_str(),
    ] {
        assert!(memory_key(&item(raw)).is_err(), "{raw} must be refused");
    }
}
