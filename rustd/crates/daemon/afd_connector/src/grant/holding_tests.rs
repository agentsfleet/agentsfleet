#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use super::{HANDLE_INTEGRATION, non_empty_str};
use crate::grant::parse::HANDLE_LABEL;

/// A handle with no label still names a connection.
///
/// Four of the five connectors land a label; the shape that does not must
/// read as connected-without-a-name rather than as no connection, because
/// the marker and the label answer different questions.
#[test]
fn a_labelless_handle_is_still_a_connection() {
    let handle: serde_json::Value =
        serde_json::from_str(r#"{"integration":"slack"}"#).expect("valid JSON fixture");

    assert!(handle.get(HANDLE_INTEGRATION).is_some());
    assert_eq!(non_empty_str(&handle, HANDLE_LABEL), None);
}

/// No unusable label shape reaches a dashboard card.
///
/// The empty string is the one worth pinning: it is present, so a reader
/// checking only for presence would render a card with a blank name.
#[test]
fn no_unusable_label_shape_is_rendered() {
    for stored in [
        r#"{"label":""}"#,
        r#"{"label":null}"#,
        r#"{"label":42}"#,
        r#"{"label":{"nested":"x"}}"#,
        "{}",
    ] {
        let handle: serde_json::Value = serde_json::from_str(stored).expect("valid JSON fixture");
        assert_eq!(
            non_empty_str(&handle, HANDLE_LABEL),
            None,
            "`{stored}` names no label"
        );
    }
}

/// A label that IS set is read verbatim.
#[test]
fn a_set_label_is_read_as_written() {
    let handle: serde_json::Value =
        serde_json::from_str(r#"{"integration":"jira","label":"Acme Site"}"#)
            .expect("valid JSON fixture");

    assert_eq!(non_empty_str(&handle, HANDLE_LABEL), Some("Acme Site"));
}
